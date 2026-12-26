/* vplay - films (K236, k236-video-1 and -2): an MP4, MKV, WebM or AVI
 * file decoded by FFmpeg's own decoders (tools/build-ffmpeg.sh) and
 * shown in a window with its sound, the sound's clock the master; or,
 * with -c, every frame and sample decoded as fast as it goes and their
 * MD5s printed, for the boot test to compare with the host's FFmpeg
 * (video-codecs-test.sh).
 *
 *   vplay [-s SUBTITLES.srt] [-t THREADS] FILE
 *                                  play FILE in a window, with its sound
 *                                  (and FILE's name with .srt, if there
 *                                  is one, its subtitles)
 *   vplay -c [-q] [-t THREADS] FILE
 *                                  decode FILE; with -q, the totals only
 *
 * Pictures: H.264, VP9 and Motion JPEG. Sound: AAC, Opus, Vorbis and
 * PCM (8 or 16-bit), made 16-bit here (vplay.h) and played through the
 * audio service (libc's taaj/audio.h) by a thread of its own.
 *
 * The log, for tests and for the user:
 *   [vplay] NAME: 640x360, h264 (High), 25.00 frames a second, mov,mp4,m4a,3gp,3g2,mj2, 2 thread(s)
 *   [vplay] NAME: sound: aac, 48000 Hz, 2 channel(s)      (or: no sound)
 *   [vplay] NAME: frame N md5 HEX           (-c, not -q)
 *   [vplay] NAME: N frames, md5 of all HEX, decoded in T ms: F frames a second
 *   [vplay] NAME: sound decoded: N samples, md5 HEX, peak P, rms R   (-c)
 *   [vplay] NAME: a window of WxH            (playing)
 *   [vplay] NAME: the first frame shown
 *   [vplay] NAME: the sound's clock: D ms ahead of the ear (the card's lead L ms)
 *                                  (or, the service answering POSITION:
 *                                  D ms ahead of the ear (the card's count))
 *   [vplay] NAME: to T ms                    (Left, Right: a seek)
 *   [vplay] NAME: the first frame after the seek: K ms
 *   [vplay] NAME: the window resized to WxH: the film drawn at FWxFH
 *   [vplay] NAME: paused at P ms (the sound kept: K ms queued, to play first)
 *   [vplay] NAME: playing again from P ms
 *   [vplay] NAME: the first frame after the pause: T ms, D ms from the clock
 *   [vplay] NAME: subtitles: N cue(s) from FILE.srt
 *   [vplay] NAME: subtitle K shown at T ms: ITS FIRST LINE
 *   [vplay] NAME: the bar shown at M:SS of M:SS (F of W pixels)
 *   [vplay] NAME: sound played: N samples (T ms) at R Hz, no underrun(s)
 *   [vplay] NAME: in step with the sound: frames shown A ms from it on average, B ms at most (N frames); the sound ended E ms from the frames' time
 *   [vplay] NAME: played to the end: N frames shown, M passed over
 *
 * The MD5 of a frame is that of its planes one after another, each row
 * without padding - what `ffmpeg -f framemd5` hashes for a frame. The
 * sound's is that of its 16-bit interleaved samples.
 *
 * Keys in the window: Escape stops, space pauses (the sound queued for
 * the card kept, to play first again: k236-video-3), Left and Right go
 * back or on ten seconds (to the keyframe at or before). A bar along the
 * foot shows how far the film is, while paused and for a few seconds
 * after a key or the pointer moving; a click on it goes there. SubRip
 * subtitles are drawn over the film in TheTaaJ's own font (taaj/font.h).
 * A resized window shows the film as large as fits, its proportions
 * kept. The
 * file is untrusted: FFmpeg's demuxers and decoders check it, and a
 * frame larger than TAAJ_WINDOW_SIZE_MAX a side, or not 8-bit 4:2:0,
 * 4:2:2 or 4:4:4, is decoded (and hashed) but not drawn. */
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/imgutils.h>
#include <libavutil/md5.h>

#include <taaj/audio.h>
#include <taaj/font.h>
#include <taaj/window.h>

#include "vplay.h"

static const char *name; /* the file's name, for the log */

/* Decoded sound held before it is sent: a second's worth at most; more
 * is demuxed while it holds less than RING_LOW_MS. The audio service
 * holds about 0.4 s more (taaj/audio.h). */
#define RING_MS 1000
#define RING_LOW_MS 150
/* What was taken for the card is kept this long after (the history), so
 * that a pause puts back what the audio service had queued and dropped
 * (vplay_replay): its queue is about 0.4 s. */
#define HISTORY_MS 1000
/* The sound goes to the service in pieces of this much. */
#define PIECE_MS 20
/* Video packets demuxed ahead of their decoding: the sound's read-ahead
 * (the ring and the service's queue) brings them before their time. */
#define QUEUE_MAX 1024
#define QUEUE_BYTES_MAX (32 << 20)
/* Left and Right go this far. */
#define SEEK_MS 10000.0
/* The longest wait between looks at the sound and the window. */
#define LOOK_MS 5
/* The largest subtitle file read, and the most lines of a cue drawn. */
#define SRT_BYTES_MAX (4 << 20)
#define CUE_LINES_MAX 8

static double now_ms(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec * 1e3 + (double)t.tv_nsec / 1e6;
}

static void hex(const uint8_t digest[16], char out[33])
{
    for (int i = 0; i < 16; i++)
        snprintf(out + 2 * i, 3, "%02x", digest[i]);
}

static void say_error(const char *what, int error)
{
    char text[AV_ERROR_MAX_STRING_SIZE];
    av_strerror(error, text, sizeof text);
    printf("[vplay] %s: %s: %s\n", name, what, text);
}

/* The sound: its decoder, the ring of decoded samples, the thread that
 * sends them to the audio service, and the clock it keeps. The lock
 * guards the ring, the clock and the flags below it. */
struct sound {
    AVCodecContext *codec;
    int stream;
    AVRational time_base;
    int rate, in_channels, channels; /* channels: as sent */
    size_t frame_bytes, piece_bytes;
    taaj_audio *card;
    pthread_t thread;
    int threaded;
    /* -c */
    struct AVMD5 *md5;
    double samples, peak, squares;

    pthread_mutex_t lock;
    pthread_cond_t changed;
    uint8_t *ring;
    size_t ring_size, ring_head, ring_fill;
    int generation; /* a flush's: what was taken before it is not counted */
    int busy;       /* the thread is sending */
    int quit, failed;
    int based;      /* the clock's start was set by the first samples since a start */
    int held;       /* paused: the thread sends nothing */
    struct vplay_aclock clock;
    /* What the thread took from the ring since the clock's start, the
     * newest history_fill bytes of it kept (a ring of history_size whose
     * next byte goes at history_end): sent again after a pause. */
    uint8_t *history;
    size_t history_size, history_end, history_fill;
    double taken;   /* frames taken since the clock's start */
    double depth;   /* the clock's, kept across seeks; negative: not measured */
    double sent_total;
    double kept_ms; /* put back by the last pause */
    /* The card's count (audio-rest-1, POSITION): the main thread's. */
    int no_position;  /* the service does not answer it: the guess */
    int position_failures; /* errors in a row since its last answer */
    int said_clock;   /* the clock's line printed */
    double asked_ms;  /* monotonic ms POSITION was last asked */

    /* The main thread's: */
    int16_t *convert;
    size_t convert_size;
    uint8_t *pending; /* converted samples waiting for room */
    size_t pending_bytes, pending_size;
    double pending_ms;
    double skip_until;
    int decoder_done; /* the decoder gave its last frame */
    int formats_dropped;
    int took_any;     /* a decoded frame was taken (K238: its format is then the sound's) */
};

struct player {
    AVFormatContext *format;
    AVCodecContext *codec;
    int stream;
    AVRational time_base;
    double frame_ms, duration_ms;
    int check, quiet;
    struct sound sound;
    int has_sound; /* playing it: a card, started */
    /* -c */
    struct AVMD5 *all;
    uint8_t *buffer;
    int buffer_size;
    /* the window */
    taaj_window *window;
    struct vplay_format pixel;
    uint32_t width, height; /* the window's */
    uint32_t film_width, film_height;
    AVFrame *last;          /* the frame shown last, for a redraw */
    /* the packets and frames */
    AVPacket *queue[QUEUE_MAX];
    int queue_head, queue_count;
    size_t queue_bytes;
    AVFrame *frame;
    int have_frame, eof, video_flushed, video_done;
    /* the time */
    double wall_start;   /* without sound: monotonic ms at film time 0 */
    double skip_until;
    int first, sought;
    int paused, stopped;
    int sound_kept; /* the pause kept the sound (sound_hold) */
    int resumed;    /* played again: the next frame shown is said */
    double paused_at, paused_position;
    double last_shown_at, last_pts;
    struct vplay_drift drift;
    long frames, shown, passed, broken;
    /* what is laid over the film (k236-video-3) */
    taaj_fonts *fonts;          /* made when first wanted */
    int fonts_failed;
    char *srt;                  /* the subtitle file's bytes */
    struct vplay_cue *cues;
    size_t cue_count;
    long cue_said;              /* the last cue logged; -1: none */
    double bar_until;           /* monotonic ms the bar shows to (or paused) */
    int bar_said;               /* logged since it last showed */
    uint8_t buttons;            /* the pointer's, as last seen */
};

/* ---- the sound ---- */

static double ring_ms(const struct sound *s)
{
    return (double)s->ring_fill / (double)s->frame_bytes * 1e3 / s->rate;
}

/* `n` bytes taken for the card into the history, the oldest let go. */
static void history_add(struct sound *s, const uint8_t *piece, size_t n)
{
    s->taken += (double)(n / s->frame_bytes);
    if (n > s->history_size) {
        piece += n - s->history_size;
        n = s->history_size;
    }
    size_t first = s->history_size - s->history_end < n ? s->history_size - s->history_end : n;
    memcpy(s->history + s->history_end, piece, first);
    memcpy(s->history, piece + first, n - first);
    s->history_end = (s->history_end + n) % s->history_size;
    s->history_fill = s->history_fill + n > s->history_size ? s->history_size : s->history_fill + n;
}

/* The clock started again at film time `base_ms`, the history with it. */
static void clock_restart(struct sound *s, double base_ms)
{
    vplay_aclock_start(&s->clock, s->rate, base_ms, s->depth);
    s->taken = 0;
    s->history_fill = 0;
}

/* The thread: pieces of the ring to the audio service, which keeps it
 * at the sound's pace; each send's times make the clock. */
static void *sound_thread(void *argument)
{
    struct sound *s = argument;
    uint8_t *piece = malloc(s->piece_bytes);
    pthread_mutex_lock(&s->lock);
    if (!piece)
        s->failed = 1;
    for (;;) {
        while (!s->quit && (s->ring_fill == 0 || s->failed || s->held))
            pthread_cond_wait(&s->changed, &s->lock);
        if (s->quit)
            break;
        size_t n = s->ring_fill < s->piece_bytes ? s->ring_fill : s->piece_bytes;
        n -= n % s->frame_bytes;
        size_t first = s->ring_size - s->ring_head < n ? s->ring_size - s->ring_head : n;
        memcpy(piece, s->ring + s->ring_head, first);
        memcpy(piece + first, s->ring, n - first);
        s->ring_head = (s->ring_head + n) % s->ring_size;
        s->ring_fill -= n;
        history_add(s, piece, n);
        vplay_aclock_sending(&s->clock, (double)(n / s->frame_bytes));
        int generation = s->generation;
        s->busy = 1;
        pthread_cond_broadcast(&s->changed);
        pthread_mutex_unlock(&s->lock);

        double before = now_ms();
        int sent = taaj_audio_samples(s->card, piece, n);
        double after = now_ms();

        pthread_mutex_lock(&s->lock);
        if (generation == s->generation) {
            if (sent < 0) {
                s->failed = 1;
                printf("[vplay] %s: the card refused the sound (%s): the film plays on without it\n", name,
                       strerror(errno));
            } else {
                double frames = (double)(n / s->frame_bytes);
                s->sent_total += frames;
                if (vplay_aclock_sent(&s->clock, frames, before, after)) {
                    /* The depth counted the card's lead as heard: added. */
                    pthread_mutex_unlock(&s->lock);
                    struct taaj_audio_latency latency = { 0 };
                    int asked = taaj_audio_latency(s->card, &latency);
                    pthread_mutex_lock(&s->lock);
                    double lead_ms = asked == 0 ? latency.lead / 1e3 : 0;
                    if (generation == s->generation)
                        s->clock.depth += lead_ms * s->rate / 1e3;
                    s->depth = s->clock.depth;
                    /* Said by the card's count instead where the
                     * service answers it (sound_ask_position). */
                    if (!s->said_clock && s->no_position)
                        printf("[vplay] %s: the sound's clock: %.1f ms ahead of the ear (the card's lead %.1f ms)\n",
                               name, s->depth * 1e3 / s->rate, lead_ms);
                    if (s->no_position)
                        s->said_clock = 1;
                }
            }
        }
        s->busy = 0;
        pthread_cond_broadcast(&s->changed);
    }
    pthread_mutex_unlock(&s->lock);
    free(piece);
    return NULL;
}

/* Whatever is held or being sent dropped, and the card stopped: for a
 * seek or a pause. The thread is idle when it returns. */
static void sound_flush(struct sound *s)
{
    pthread_mutex_lock(&s->lock);
    s->generation++;
    s->ring_fill = s->ring_head = 0;
    s->based = 0;
    s->held = 0;
    clock_restart(s, 0);
    pthread_mutex_unlock(&s->lock);
    taaj_audio_stop(s->card); /* a send waiting returns */
    pthread_mutex_lock(&s->lock);
    while (s->busy)
        pthread_cond_wait(&s->changed, &s->lock);
    pthread_mutex_unlock(&s->lock);
    s->pending_bytes = 0;
    s->decoder_done = 0;
    avcodec_flush_buffers(s->codec);
}

/* The card's count asked (audio-rest-1): POSITION, at most every
 * VPLAY_POSITION_EVERY_MS (or now, if `now_too`), made the clock's fix.
 * Asked by the main thread only - the one that seeks, pauses and starts
 * the card again - so a reading is of the card's current start; one
 * taken across a flush or a pause (the generation moved) is dropped.
 * If the service does not answer it, the clock keeps its guess. */
static void sound_ask_position(struct sound *s, int now_too)
{
    pthread_mutex_lock(&s->lock);
    double now = now_ms();
    int ask = !s->no_position && !s->held && s->clock.start_ms >= 0
              && (now_too || now - s->asked_ms >= VPLAY_POSITION_EVERY_MS);
    int generation = s->generation;
    if (ask)
        s->asked_ms = now;
    pthread_mutex_unlock(&s->lock);
    if (!ask)
        return;
    struct taaj_audio_position position;
    double before = now_ms();
    int asked = taaj_audio_position(s->card, &position);
    int error = errno;
    double after = now_ms();
    pthread_mutex_lock(&s->lock);
    if (asked < 0) {
        /* Not answered by this service (ENOTSUP): the guess from now.
         * Any other error (EIO as the card is switched or unplugged,
         * ENOMEM) is passed over - the guess takes over only after
         * VPLAY_POSITION_FAILURES of them in a row. */
        if (error != EAGAIN && (error == ENOTSUP || ++s->position_failures >= VPLAY_POSITION_FAILURES)) {
            s->no_position = 1;
            vplay_aclock_guess(&s->clock, after);
            printf("[vplay] %s: the card's count is not answered (%s): the clock reckoned from the sends\n", name,
                   strerror(error));
            if (!s->said_clock && s->depth >= 0) {
                /* The guess was measured meanwhile and not said. */
                s->said_clock = 1;
                printf("[vplay] %s: the sound's clock: %.1f ms ahead of the ear (reckoned)\n", name,
                       s->depth * 1e3 / s->rate);
            }
        }
    } else if (generation == s->generation && !s->held) {
        s->position_failures = 0;
        vplay_aclock_played(&s->clock, (double)position.played, (before + after) / 2);
        double ahead = s->clock.sent - (double)position.played;
        if (!s->said_clock && s->clock.by_position && position.played > 0
            && s->clock.sent * 1e3 / s->rate >= VPLAY_DEPTH_AFTER_MS) {
            s->said_clock = 1;
            printf("[vplay] %s: the sound's clock: %.1f ms ahead of the ear (the card's count)\n", name,
                   (ahead > 0 ? ahead : 0) * 1e3 / s->rate);
        }
    }
    pthread_mutex_unlock(&s->lock);
}

/* The film time heard now; negative before the first send. */
static double sound_clock(struct sound *s)
{
    sound_ask_position(s, 0);
    pthread_mutex_lock(&s->lock);
    double ms = vplay_aclock_ms(&s->clock, now_ms());
    pthread_mutex_unlock(&s->lock);
    return ms;
}

/* The pending samples into the ring, if there is room. */
static void sound_unpend(struct sound *s)
{
    if (!s->pending_bytes)
        return;
    pthread_mutex_lock(&s->lock);
    if (s->ring_size - s->ring_fill >= s->pending_bytes) {
        if (!s->based) {
            clock_restart(s, s->pending_ms);
            s->based = 1;
        }
        size_t tail = (s->ring_head + s->ring_fill) % s->ring_size;
        size_t first = s->ring_size - tail < s->pending_bytes ? s->ring_size - tail : s->pending_bytes;
        memcpy(s->ring + tail, s->pending, first);
        memcpy(s->ring, s->pending + first, s->pending_bytes - first);
        s->ring_fill += s->pending_bytes;
        s->pending_bytes = 0;
        pthread_cond_broadcast(&s->changed);
    }
    pthread_mutex_unlock(&s->lock);
}

static int sound_begin(struct player *p);
static void sound_end_thread(struct sound *s);

/* The sound's real format, from its first decoded frame (K238,
 * small-audio-1; `vplay_sound_adopts` says when): the rate, channels and
 * sizes made its; while playing, the thread ended and the card, the
 * ring and the thread started again in it - nothing was taken yet, so
 * nothing is lost. -1 if it cannot play so: the frame is left out. */
static int sound_reformat(struct player *p, int rate, int channels)
{
    struct sound *s = &p->sound;
    int out = vplay_out_channels(channels);
    if (out < 1)
        return -1;
    printf("[vplay] %s: sound: %d Hz, %d channel(s) as decoded (the film said %d Hz, %d)%s\n", name, rate, channels,
           s->rate, s->in_channels, out != channels ? " (the first two played)" : "");
    s->rate = rate;
    s->in_channels = channels;
    s->channels = out;
    s->frame_bytes = 2 * (size_t)s->channels;
    s->piece_bytes = (size_t)s->rate * PIECE_MS / 1000 * s->frame_bytes;
    if (s->piece_bytes < s->frame_bytes)
        s->piece_bytes = s->frame_bytes;
    if (!s->threaded)
        return 0; /* -c, or no card: only the sizes */
    sound_end_thread(s);
    if (!sound_begin(p)) {
        p->has_sound = 0;
        return -1;
    }
    return 0;
}

/* A decoded frame of sound made 16-bit: into the ring, or pending (-c:
 * hashed). Samples before an exact seek's target are left out. */
static void sound_take(struct player *p, const AVFrame *frame)
{
    struct sound *s = &p->sound;
    if (!p->check && !p->has_sound)
        return; /* the sound given up (a reformat that failed): no ring, no lock */
    enum vplay_sample kind;
    int planar = av_sample_fmt_is_planar(frame->format);
    switch (av_get_packed_sample_fmt(frame->format)) {
    case AV_SAMPLE_FMT_U8: kind = VPLAY_U8; break;
    case AV_SAMPLE_FMT_S16: kind = VPLAY_S16; break;
    case AV_SAMPLE_FMT_S32: kind = VPLAY_S32; break;
    case AV_SAMPLE_FMT_FLT: kind = VPLAY_FLT; break;
    case AV_SAMPLE_FMT_DBL: kind = VPLAY_DBL; break;
    default: s->formats_dropped++; return;
    }
    /* An empty frame first: it neither reformats nor counts as taken. */
    if (frame->nb_samples <= 0) {
        s->formats_dropped++;
        return;
    }
    if ((frame->sample_rate != s->rate || frame->ch_layout.nb_channels != s->in_channels)
        && (!vplay_sound_adopts(s->took_any, frame->sample_rate, frame->ch_layout.nb_channels)
            || sound_reformat(p, frame->sample_rate, frame->ch_layout.nb_channels) < 0)) {
        s->formats_dropped++; /* the sound changed its format mid-film */
        return;
    }
    s->took_any = 1;
    size_t frames = (size_t)frame->nb_samples;
    size_t bytes = frames * s->frame_bytes;
    if (bytes > s->convert_size) {
        free(s->convert);
        s->convert = malloc(bytes);
        s->convert_size = s->convert ? bytes : 0;
        if (!s->convert)
            return;
    }
    vplay_interleave(kind, planar, (const uint8_t *const *)frame->extended_data, s->in_channels, s->channels, frames,
                     s->convert);
    int64_t pts = frame->best_effort_timestamp;
    double at = pts != AV_NOPTS_VALUE ? (double)pts * av_q2d(s->time_base) * 1e3 : 0;
    const uint8_t *from = (const uint8_t *)s->convert;
    if (at < s->skip_until) {
        double cut = (s->skip_until - at) * s->rate / 1e3;
        size_t drop = cut >= (double)frames ? frames : (size_t)cut;
        from += drop * s->frame_bytes;
        bytes -= drop * s->frame_bytes;
        at += (double)drop * 1e3 / s->rate;
        if (!bytes)
            return;
    }
    if (p->check) {
        av_md5_update(s->md5, from, bytes);
        const int16_t *v = (const int16_t *)from;
        for (size_t i = 0; i < bytes / 2; i++) {
            double x = v[i] < 0 ? -(double)v[i] : (double)v[i];
            if (x > s->peak)
                s->peak = x;
            s->squares += (double)v[i] * v[i];
        }
        s->samples += (double)(bytes / s->frame_bytes);
        return;
    }
    if (bytes > s->pending_size) {
        free(s->pending);
        s->pending = malloc(bytes);
        s->pending_size = s->pending ? bytes : 0;
        if (!s->pending)
            return;
    }
    memcpy(s->pending, from, bytes);
    s->pending_bytes = bytes;
    s->pending_ms = at;
    sound_unpend(s);
}

/* The sound's decoder emptied of frames while there is room for them. */
static void sound_decode(struct player *p, AVFrame *frame)
{
    struct sound *s = &p->sound;
    while (!s->pending_bytes && !s->decoder_done) {
        int error = avcodec_receive_frame(s->codec, frame);
        if (error == AVERROR(EAGAIN))
            return;
        if (error == AVERROR_EOF) {
            s->decoder_done = 1;
            return;
        }
        if (error < 0) {
            p->broken++;
            continue;
        }
        sound_take(p, frame);
        av_frame_unref(frame);
    }
}

/* Its decoder, if the film has sound FFmpeg here decodes. */
static int sound_open(struct player *p)
{
    struct sound *s = &p->sound;
    const AVCodec *decoder = NULL;
    s->stream = av_find_best_stream(p->format, AVMEDIA_TYPE_AUDIO, -1, p->stream, &decoder, 0);
    if (s->stream < 0 || !decoder) {
        printf("[vplay] %s: no sound%s\n", name, s->stream == AVERROR_DECODER_NOT_FOUND ? " this player decodes" : "");
        return 0;
    }
    AVStream *stream = p->format->streams[s->stream];
    s->time_base = stream->time_base;
    s->codec = avcodec_alloc_context3(decoder);
    if (!s->codec || avcodec_parameters_to_context(s->codec, stream->codecpar) < 0
        || avcodec_open2(s->codec, decoder, NULL) < 0) {
        printf("[vplay] %s: the sound's decoder would not start: no sound\n", name);
        avcodec_free_context(&s->codec);
        return 0;
    }
    s->rate = s->codec->sample_rate;
    s->in_channels = s->codec->ch_layout.nb_channels;
    s->channels = vplay_out_channels(s->in_channels);
    if (s->rate < 1 || s->rate > 192000 || s->channels < 1) {
        printf("[vplay] %s: sound of %d Hz, %d channel(s): not played\n", name, s->rate, s->in_channels);
        avcodec_free_context(&s->codec);
        return 0;
    }
    s->frame_bytes = 2 * (size_t)s->channels;
    s->piece_bytes = (size_t)s->rate * PIECE_MS / 1000 * s->frame_bytes;
    if (s->piece_bytes < s->frame_bytes)
        s->piece_bytes = s->frame_bytes;
    s->skip_until = -1e300;
    s->depth = -1;
    printf("[vplay] %s: sound: %s, %d Hz, %d channel(s)%s\n", name, decoder->name, s->rate, s->in_channels,
           s->channels != s->in_channels ? " (the first two played)" : "");
    return 1;
}

/* The thread ended, its ring and history let go (K238's sound_reformat:
 * nothing was taken, so the ring is empty and the thread waits). */
static void sound_end_thread(struct sound *s)
{
    pthread_mutex_lock(&s->lock);
    s->quit = 1;
    pthread_cond_broadcast(&s->changed);
    pthread_mutex_unlock(&s->lock);
    pthread_join(s->thread, NULL);
    pthread_mutex_destroy(&s->lock);
    pthread_cond_destroy(&s->changed);
    s->threaded = 0;
    s->quit = 0;
    free(s->ring);
    free(s->history);
    s->ring = s->history = NULL;
    s->ring_head = s->ring_fill = 0;
    s->history_end = s->history_fill = 0;
}

/* The card, the ring and the thread: 1 if the film plays with sound. */
static int sound_start(struct player *p)
{
    struct sound *s = &p->sound;
    s->card = taaj_audio_open();
    if (!s->card) {
        printf("[vplay] %s: no sound card (%s): the film plays without sound\n", name, strerror(errno));
        return 0;
    }
    return sound_begin(p);
}

/* The card started in the sound's format, the ring and the thread. */
static int sound_begin(struct player *p)
{
    struct sound *s = &p->sound;
    if (taaj_audio_start(s->card, (uint32_t)s->rate, (unsigned)s->channels) < 0) {
        printf("[vplay] %s: the card would not start (%s): the film plays without sound\n", name, strerror(errno));
        return 0;
    }
    /* From here a failure stops the card it started (small-audio-1): the
     * service's stream is not left open with nothing to feed it. */
    int locked = 0, signalled = 0;
    s->ring_size = (size_t)s->rate * RING_MS / 1000 * s->frame_bytes;
    s->ring = malloc(s->ring_size);
    s->history_size = (size_t)s->rate * HISTORY_MS / 1000 * s->frame_bytes;
    s->history = malloc(s->history_size);
    if (s->ring && s->history)
        locked = !pthread_mutex_init(&s->lock, NULL);
    if (locked)
        signalled = !pthread_cond_init(&s->changed, NULL);
    if (!signalled) {
        printf("[vplay] %s: out of memory: the film plays without sound\n", name);
        goto failed;
    }
    clock_restart(s, 0);
    if (pthread_create(&s->thread, NULL, sound_thread, s)) {
        printf("[vplay] %s: no thread for the sound: the film plays without it\n", name);
        goto failed;
    }
    s->threaded = 1;
    return 1;
failed:
    taaj_audio_stop(s->card);
    if (signalled)
        pthread_cond_destroy(&s->changed);
    if (locked)
        pthread_mutex_destroy(&s->lock);
    free(s->ring);
    free(s->history);
    s->ring = s->history = NULL;
    return 0;
}

/* ---- the picture ---- */

/* -c: the frame's MD5, printed unless -q, and added to the whole's. */
static int hash(struct player *p, const AVFrame *frame)
{
    int size = av_image_get_buffer_size(frame->format, frame->width, frame->height, 1);
    if (size < 0)
        return size;
    if (size > p->buffer_size) {
        av_free(p->buffer);
        p->buffer = av_malloc((size_t)size);
        p->buffer_size = p->buffer ? size : 0;
        if (!p->buffer)
            return AVERROR(ENOMEM);
    }
    int copied = av_image_copy_to_buffer(p->buffer, size, (const uint8_t *const *)frame->data, frame->linesize,
                                         frame->format, frame->width, frame->height, 1);
    if (copied < 0)
        return copied;
    av_md5_update(p->all, p->buffer, (size_t)copied);
    if (!p->quiet) {
        uint8_t digest[16];
        char text[33];
        av_md5_sum(digest, p->buffer, (size_t)copied);
        hex(digest, text);
        printf("[vplay] %s: frame %ld md5 %s\n", name, p->frames, text);
    }
    return 0;
}

/* The frame as vplay.h draws it: 0 if it is not a picture it draws. */
static int picture_of(const AVFrame *frame, struct vplay_picture *pic)
{
    int full = frame->color_range == AVCOL_RANGE_JPEG;
    switch (frame->format) {
    case AV_PIX_FMT_YUVJ420P: full = 1; /* fall through */
    case AV_PIX_FMT_YUV420P: pic->shift_x = 1, pic->shift_y = 1; break;
    case AV_PIX_FMT_YUVJ422P: full = 1; /* fall through */
    case AV_PIX_FMT_YUV422P: pic->shift_x = 1, pic->shift_y = 0; break;
    case AV_PIX_FMT_YUVJ444P: full = 1; /* fall through */
    case AV_PIX_FMT_YUV444P: pic->shift_x = 0, pic->shift_y = 0; break;
    default: return 0;
    }
    if (frame->width <= 0 || frame->height <= 0 || frame->width > TAAJ_WINDOW_SIZE_MAX
        || frame->height > TAAJ_WINDOW_SIZE_MAX)
        return 0;
    for (int i = 0; i < 3; i++) {
        pic->plane[i] = frame->data[i];
        pic->line[i] = frame->linesize[i];
    }
    pic->width = (uint32_t)frame->width;
    pic->height = (uint32_t)frame->height;
    pic->full_range = full;
    return 1;
}

/* ---- what is laid over the film (k236-video-3) ---- */

static taaj_fonts *fonts_of(struct player *p)
{
    if (!p->fonts && !p->fonts_failed) {
        p->fonts = taaj_fonts_new(0);
        p->fonts_failed = !p->fonts;
        if (p->fonts)
            taaj_fonts_load_family(p->fonts, TAAJ_FONT_SANS, TAAJ_FONT_SANS_DIR);
    }
    return p->fonts;
}

struct canvas {
    uint32_t *pixels;
    size_t stride;
    uint32_t width, height;
    const struct vplay_format *format;
};

/* A box of (r, g, b) at `alpha` over the canvas, clipped. */
static void fill(const struct canvas *c, int32_t x, int32_t y, int32_t w, int32_t h, uint8_t r, uint8_t g, uint8_t b,
                 uint8_t alpha)
{
    int32_t x1 = x + w, y1 = y + h;
    x = x < 0 ? 0 : x;
    y = y < 0 ? 0 : y;
    x1 = x1 > (int32_t)c->width ? (int32_t)c->width : x1;
    y1 = y1 > (int32_t)c->height ? (int32_t)c->height : y1;
    for (int32_t row = y; row < y1; row++) {
        uint32_t *line = c->pixels + (size_t)row * c->stride;
        for (int32_t col = x; col < x1; col++)
            line[col] = vplay_blend(c->format, line[col], r, g, b, alpha);
    }
}

/* `text` in white with a dark shadow a pixel down and right, its pen
 * starting at (x, baseline), clipped to the canvas. */
static void text_at(struct player *p, const struct canvas *c, int32_t x, int32_t baseline, const char *text,
                    size_t length, int size)
{
    taaj_fonts *fonts = fonts_of(p);
    if (!fonts)
        return;
    for (int pass = 0; pass < 2; pass++) {
        int32_t pen = x + (pass ? 0 : 1), base = baseline + (pass ? 0 : 1);
        uint8_t v = pass ? 255 : 0;
        for (size_t at = 0; at < length;) {
            taaj_glyph g;
            at = taaj_font_next(fonts, TAAJ_FONT_SANS, size, text, length, at, &g);
            for (uint32_t gy = 0; g.coverage && gy < g.height; gy++) {
                int32_t py = base - g.top + (int32_t)gy;
                if (py < 0 || py >= (int32_t)c->height)
                    continue;
                uint32_t *line = c->pixels + (size_t)py * c->stride;
                for (uint32_t gx = 0; gx < g.width; gx++) {
                    int32_t px = pen + g.left + (int32_t)gx;
                    uint8_t alpha = g.coverage[gy * g.width + gx];
                    if (px >= 0 && px < (int32_t)c->width && alpha)
                        line[px] = vplay_blend(c->format, line[px], v, v, v, alpha);
                }
            }
            pen += g.advance;
        }
    }
}

/* The bar's place: from x0, `width` pixels, its top at y. */
static void bar_place(const struct player *p, uint32_t window_width, uint32_t window_height, int32_t *x0, uint32_t *width,
                      int32_t *y)
{
    /* The time's room at the right: "h:mm:ss / h:mm:ss" at 14 px. */
    uint32_t room = window_width >= 240 ? 130 : 0;
    *x0 = VPLAY_BAR_MARGIN;
    *width = window_width > 2 * VPLAY_BAR_MARGIN + room ? window_width - 2 * VPLAY_BAR_MARGIN - room : 0;
    *y = (int32_t)window_height - VPLAY_BAR_MARGIN - VPLAY_BAR_HEIGHT;
    (void)p;
}

static int bar_showing(const struct player *p)
{
    return p->paused || now_ms() < p->bar_until;
}

static void bar_draw(struct player *p, const struct canvas *c, double at)
{
    int32_t x0, y;
    uint32_t width;
    bar_place(p, c->width, c->height, &x0, &width, &y);
    if (width == 0 || y < 0)
        return;
    uint32_t filled = vplay_bar_fill(at, p->duration_ms, width);
    fill(c, x0 - 2, y - 2, (int32_t)width + 4, VPLAY_BAR_HEIGHT + 4, 0, 0, 0, 120);
    fill(c, x0, y, (int32_t)filled, VPLAY_BAR_HEIGHT, 255, 255, 255, 230);
    fill(c, x0 + (int32_t)filled, y, (int32_t)(width - filled), VPLAY_BAR_HEIGHT, 255, 255, 255, 70);
    char now[16], all[16], text[40];
    vplay_time_text(at, now);
    vplay_time_text(p->duration_ms, all);
    int n = snprintf(text, sizeof text, "%s / %s", now, p->duration_ms > 0 ? all : "?");
    if (c->width >= 240)
        text_at(p, c, x0 + (int32_t)width + 10, y + VPLAY_BAR_HEIGHT + 1, text, (size_t)n, 14);
    if (!p->bar_said) {
        printf("[vplay] %s: the bar shown at %s of %s (%u of %u pixels)\n", name, now, p->duration_ms > 0 ? all : "?",
               filled, width);
        p->bar_said = 1;
    }
}

/* The cue showing at film time `at`, its lines wrapped to the window and
 * stacked above the window's foot (above the bar when it shows). */
static void subtitle_draw(struct player *p, const struct canvas *c, double at, int bar)
{
    long k = vplay_srt_at(p->cues, p->cue_count, at);
    if (k < 0)
        return;
    const struct vplay_cue *cue = &p->cues[k];
    char clean[1024];
    size_t length = cue->length < sizeof clean ? cue->length : sizeof clean;
    length = vplay_srt_clean(p->srt + cue->at, length, clean);
    if (k != p->cue_said) {
        size_t first = 0;
        while (first < length && clean[first] != '\n')
            first++;
        printf("[vplay] %s: subtitle %ld shown at %.0f ms: %.*s\n", name, k + 1, at, (int)first, clean);
        p->cue_said = k;
    }
    taaj_fonts *fonts = fonts_of(p);
    if (!fonts)
        return;
    int size = (int)(c->height / 16);
    size = size < 12 ? 12 : size > 40 ? 40 : size;
    int most = (int)c->width * 9 / 10;
    /* The lines, each cue line split to fit `most`. */
    size_t starts[CUE_LINES_MAX], lengths[CUE_LINES_MAX];
    int widths[CUE_LINES_MAX], lines = 0;
    for (size_t i = 0; i < length && lines < CUE_LINES_MAX;) {
        size_t e = i;
        while (e < length && clean[e] != '\n')
            e++;
        size_t from = i;
        while (from < e && lines < CUE_LINES_MAX) {
            int w;
            size_t cut = taaj_font_split(fonts, TAAJ_FONT_SANS, size, clean + from, e - from, most, &w);
            if (cut == 0)
                cut = e - from;
            starts[lines] = from;
            lengths[lines] = cut;
            widths[lines] = w;
            lines++;
            from += cut;
            while (from < e && clean[from] == ' ')
                from++;
        }
        i = e + 1;
    }
    int line_height = size * 5 / 4;
    int32_t bottom = (int32_t)c->height - (bar ? VPLAY_BAR_REACH + 6 : 12);
    for (int l = 0; l < lines; l++) {
        int32_t baseline = bottom - (lines - 1 - l) * line_height - size / 4;
        int32_t x = ((int32_t)c->width - widths[l]) / 2;
        text_at(p, c, x < 0 ? 0 : x, baseline, clean + starts[l], lengths[l], size);
    }
}

/* What lies over the film: its subtitle at `at`, and the bar if it shows
 * (then logged once a showing). */
static void overlay(struct player *p, uint32_t *pixels, size_t stride, uint32_t width, uint32_t height, double at)
{
    struct canvas c = { pixels, stride, width, height, &p->pixel };
    int bar = bar_showing(p);
    if (!bar)
        p->bar_said = 0;
    if (p->cue_count)
        subtitle_draw(p, &c, at, bar);
    if (bar)
        bar_draw(p, &c, at);
}

/* A subtitle file read: `path`, or (NULL) the film's own name with .srt
 * for its extension, if there is one. */
static void subtitles_open(struct player *p, const char *film, const char *path)
{
    char guess[1024];
    if (!path) {
        const char *dot = strrchr(film, '.');
        const char *slash = strrchr(film, '/');
        size_t stem = dot && (!slash || dot > slash) ? (size_t)(dot - film) : strlen(film);
        if (stem + 5 > sizeof guess)
            return;
        memcpy(guess, film, stem);
        memcpy(guess + stem, ".srt", 5);
        path = guess;
    }
    FILE *f = fopen(path, "rb");
    if (!f) {
        if (path != guess)
            printf("[vplay] %s: no subtitles: %s: %s\n", name, path, strerror(errno));
        return;
    }
    p->srt = malloc(SRT_BYTES_MAX);
    size_t length = p->srt ? fread(p->srt, 1, SRT_BYTES_MAX, f) : 0;
    int whole = p->srt && feof(f);
    fclose(f);
    if (!whole) {
        printf("[vplay] %s: no subtitles: %s is larger than %d bytes\n", name, path, SRT_BYTES_MAX);
        free(p->srt);
        p->srt = NULL;
        return;
    }
    /* A cue takes 25 bytes at the least ("0:00:00,0 --> 0:00:00,0" and a
     * line of text). */
    size_t most = length / 25 + 1;
    p->cues = malloc(most * sizeof *p->cues);
    if (p->cues)
        p->cue_count = vplay_srt_parse(p->srt, length, p->cues, most);
    const char *base = strrchr(path, '/') ? strrchr(path, '/') + 1 : path;
    printf("[vplay] %s: subtitles: %zu cue(s) from %s\n", name, p->cue_count, base);
}

/* `frame` (or, NULL, black) drawn in the window as large as fits, black
 * bars around it. 0 if there was nothing to draw it in. */
static int draw(struct player *p, const AVFrame *frame, double at)
{
    struct vplay_picture pic;
    if (frame && !picture_of(frame, &pic))
        return 0;
    uint32_t width, height;
    size_t stride;
    uint32_t *pixels = taaj_window_pixels(p->window, &width, &height, &stride);
    if (!pixels)
        return 0;
    uint32_t w = width < p->width ? width : p->width;
    uint32_t h = height < p->height ? height : p->height;
    uint32_t x = 0, y = 0, fw = 0, fh = 0;
    if (frame)
        vplay_place(pic.width, pic.height, w, h, &x, &y, &fw, &fh);
    uint32_t black = vplay_pixel(&p->pixel, 0, 0, 0);
    for (uint32_t row = 0; row < h; row++) {
        uint32_t *line = pixels + (size_t)row * stride;
        if (row < y || row >= y + fh) {
            for (uint32_t col = 0; col < w; col++)
                line[col] = black;
            continue;
        }
        for (uint32_t col = 0; col < x; col++)
            line[col] = black;
        for (uint32_t col = x + fw; col < w; col++)
            line[col] = black;
    }
    if (frame)
        vplay_draw(&pic, pixels, stride, x, y, fw, fh, &p->pixel);
    overlay(p, pixels, stride, w, h, at);
    taaj_window_damage(p->window, 0, 0, w, h);
    return 1;
}

/* A video packet kept until its decoding. */
static int queue_push(struct player *p, AVPacket *packet)
{
    if (p->queue_count == QUEUE_MAX)
        return -1;
    AVPacket *copy = av_packet_alloc();
    if (!copy)
        return -1;
    av_packet_move_ref(copy, packet);
    p->queue[(p->queue_head + p->queue_count) % QUEUE_MAX] = copy;
    p->queue_count++;
    p->queue_bytes += (size_t)copy->size;
    return 0;
}

static AVPacket *queue_pop(struct player *p)
{
    AVPacket *packet = p->queue[p->queue_head];
    p->queue_head = (p->queue_head + 1) % QUEUE_MAX;
    p->queue_count--;
    p->queue_bytes -= (size_t)packet->size;
    return packet;
}

static void queue_clear(struct player *p)
{
    while (p->queue_count) {
        AVPacket *packet = queue_pop(p);
        av_packet_free(&packet);
    }
}

/* The next decoded frame, decoding queued packets for it; NULL if more
 * must be demuxed first, or the film's frames are all out. */
static AVFrame *next_frame(struct player *p)
{
    if (p->have_frame)
        return p->frame;
    for (;;) {
        int error = avcodec_receive_frame(p->codec, p->frame);
        if (error == 0) {
            p->have_frame = 1;
            p->frames++;
            return p->frame;
        }
        if (error == AVERROR_EOF) {
            p->video_done = 1;
            return NULL;
        }
        if (error != AVERROR(EAGAIN)) {
            p->broken++;
            continue;
        }
        if (p->queue_count) {
            AVPacket *packet = queue_pop(p);
            error = avcodec_send_packet(p->codec, packet);
            av_packet_free(&packet);
            if (error < 0 && error != AVERROR(EAGAIN))
                p->broken++;
            continue;
        }
        if (p->eof && !p->video_flushed) {
            avcodec_send_packet(p->codec, NULL);
            p->video_flushed = 1;
            continue;
        }
        return NULL;
    }
}

static void drop_frame(struct player *p)
{
    av_frame_unref(p->frame);
    p->have_frame = 0;
}

/* ---- playing ---- */

/* The film time now: the sound's clock, or the monotonic one from the
 * first frame for a film without sound; negative before either starts. */
static double clock_now(struct player *p)
{
    if (p->has_sound)
        return sound_clock(&p->sound);
    return p->wall_start < 0 ? -1 : now_ms() - p->wall_start;
}

/* Where the film is: the clock, or the last frame shown before it runs. */
static double position(struct player *p)
{
    double at = clock_now(p);
    return at >= 0 ? at : p->last_pts;
}

/* The sound's state looked at: once all of it was sent, the clock runs
 * on past it (a film longer than its sound); if the card failed, the
 * film goes on by the monotonic clock from where the sound was. */
static void sound_check(struct player *p)
{
    struct sound *s = &p->sound;
    pthread_mutex_lock(&s->lock);
    int failed = s->failed;
    if (s->decoder_done && !s->pending_bytes && !s->ring_fill && !s->busy)
        s->clock.ended = 1;
    double at = vplay_aclock_ms(&s->clock, now_ms());
    pthread_mutex_unlock(&s->lock);
    if (failed) {
        p->has_sound = 0;
        p->wall_start = at >= 0 ? now_ms() - at : -1;
    }
}

/* To film time `target` ms: the demuxer to the keyframe at or before it,
 * both decoders emptied, the sound stopped and started again. Exact (a
 * pause's end): what comes before `target` is decoded but not shown or
 * heard; else the film goes on from that keyframe. */
static void seek_to(struct player *p, double target, int exact)
{
    if (p->has_sound)
        sound_flush(&p->sound);
    int64_t ts = av_rescale_q((int64_t)(target * 1e3), (AVRational){ 1, 1000000 }, p->time_base);
    int error = av_seek_frame(p->format, p->stream, ts, AVSEEK_FLAG_BACKWARD);
    if (error < 0)
        say_error("cannot go to that time", error);
    avcodec_flush_buffers(p->codec);
    queue_clear(p);
    drop_frame(p);
    p->eof = p->video_flushed = p->video_done = 0;
    p->first = 1;
    p->wall_start = -1;
    p->skip_until = exact ? target : -1e300;
    if (p->has_sound) {
        p->sound.skip_until = exact ? target : -1e300;
        if (taaj_audio_start(p->sound.card, (uint32_t)p->sound.rate, (unsigned)p->sound.channels) < 0) {
            printf("[vplay] %s: the card would not start again (%s): the film plays on without sound\n", name,
                   strerror(errno));
            p->has_sound = 0;
        }
    }
    if (!exact) {
        p->sought = 1;
        p->bar_until = now_ms() + VPLAY_BAR_SHOW_MS;
        printf("[vplay] %s: to %.0f ms\n", name, target);
    }
}

/* A pause with the sound kept (k236-video-3): the thread held, the card
 * stopped - which drops the service's queue - and what the ear had not
 * yet heard of what was taken for it put back in front of the ring from
 * the history, the clock to start again where it left off. Nothing is
 * decoded again and nothing seeks. 1 if kept, and *at the film time it
 * stopped at; 0 if the history did not hold it all (then the caller
 * seeks exactly on playing again, as k236-video-2 did). */
static int sound_hold(struct player *p, double *at)
{
    struct sound *s = &p->sound;
    sound_ask_position(s, 1); /* the card's count now: what the ear heard */
    pthread_mutex_lock(&s->lock);
    s->held = 1;
    s->generation++; /* the send under way is not counted: its piece is in the history */
    double heard = s->clock.start_ms < 0 ? 0 : vplay_aclock_heard(&s->clock, now_ms());
    pthread_mutex_unlock(&s->lock);
    taaj_audio_stop(s->card); /* the service's queue dropped; a send waiting returns */
    pthread_mutex_lock(&s->lock);
    while (s->busy)
        pthread_cond_wait(&s->changed, &s->lock);
    int kept = 0;
    if (!s->based) {
        /* Nothing taken since the last start: nothing to put back. */
        *at = -1;
        kept = 1;
    } else {
        long back = vplay_replay(s->taken, heard, (double)(s->history_fill / s->frame_bytes));
        size_t bytes = back < 0 ? 0 : (size_t)back * s->frame_bytes;
        if (back >= 0 && s->ring_size - s->ring_fill >= bytes) {
            /* The newest `bytes` of the history, in front of the ring. */
            size_t from = (s->history_end + s->history_size - bytes) % s->history_size;
            size_t head = (s->ring_head + s->ring_size - bytes) % s->ring_size;
            for (size_t done = 0; done < bytes;) {
                size_t n = bytes - done;
                if (n > s->history_size - from)
                    n = s->history_size - from;
                if (n > s->ring_size - head)
                    n = s->ring_size - head;
                memcpy(s->ring + head, s->history + from, n);
                from = (from + n) % s->history_size;
                head = (head + n) % s->ring_size;
                done += n;
            }
            s->ring_head = (s->ring_head + s->ring_size - bytes) % s->ring_size;
            s->ring_fill += bytes;
            /* What was sent and counted, sent again: counted once. */
            double counted = (double)back - (s->taken - s->clock.sent);
            if (counted > 0)
                s->sent_total -= counted;
            *at = vplay_pause_position(&s->clock, s->taken, back);
            s->kept_ms = (double)back * 1e3 / s->rate;
            clock_restart(s, *at);
            kept = 1;
        }
    }
    pthread_mutex_unlock(&s->lock);
    return kept;
}

/* Playing again after sound_hold: the card started, the thread let go;
 * with no sound left to send the clock runs on from the paused time. */
static void sound_resume(struct player *p)
{
    struct sound *s = &p->sound;
    if (taaj_audio_start(s->card, (uint32_t)s->rate, (unsigned)s->channels) < 0) {
        printf("[vplay] %s: the card would not start again (%s): the film plays on without sound\n", name,
               strerror(errno));
        p->has_sound = 0;
        p->wall_start = now_ms() - p->paused_position;
        return;
    }
    pthread_mutex_lock(&s->lock);
    s->held = 0;
    if (!s->ring_fill && !s->pending_bytes && s->decoder_done)
        vplay_aclock_run_on(&s->clock, p->paused_position, now_ms());
    pthread_cond_broadcast(&s->changed);
    pthread_mutex_unlock(&s->lock);
}

static void pause_or_play(struct player *p)
{
    p->paused = !p->paused;
    if (p->paused) {
        p->paused_at = now_ms();
        p->paused_position = position(p);
        p->sound_kept = 0;
        if (p->has_sound) {
            double at;
            p->sound.kept_ms = 0;
            if (sound_hold(p, &at)) {
                p->sound_kept = 1;
                if (at >= 0)
                    p->paused_position = at;
                printf("[vplay] %s: paused at %.0f ms (the sound kept: %.0f ms queued, to play first)\n", name,
                       p->paused_position, p->sound.kept_ms);
            } else {
                sound_flush(&p->sound); /* the old way: played again by an exact seek */
                printf("[vplay] %s: paused at %.0f ms\n", name, p->paused_position);
            }
        } else {
            printf("[vplay] %s: paused at %.0f ms\n", name, p->paused_position);
        }
        /* The bar, while paused, and the subtitle of the paused time. */
        p->bar_said = 0;
        draw(p, p->last->data[0] ? p->last : NULL, p->paused_position);
        return;
    }
    if (p->has_sound && p->sound_kept) {
        sound_resume(p);
        p->resumed = 1;
    } else if (p->has_sound) {
        seek_to(p, p->paused_position, 1);
    } else if (p->wall_start >= 0) {
        p->wall_start += now_ms() - p->paused_at;
    }
    printf("[vplay] %s: playing again from %.0f ms\n", name, p->paused_position);
}

static void resize(struct player *p, uint32_t width, uint32_t height)
{
    if (width < 1)
        width = 1;
    if (height < 1)
        height = 1;
    if (width > TAAJ_WINDOW_SIZE_MAX)
        width = TAAJ_WINDOW_SIZE_MAX;
    if (height > TAAJ_WINDOW_SIZE_MAX)
        height = TAAJ_WINDOW_SIZE_MAX;
    if (taaj_window_resize(p->window, width, height) < 0)
        return;
    p->width = width;
    p->height = height;
    uint32_t x, y, fw, fh;
    vplay_place(p->film_width, p->film_height, width, height, &x, &y, &fw, &fh);
    printf("[vplay] %s: the window resized to %ux%u: the film drawn at %ux%u\n", name, width, height, fw, fh);
    draw(p, p->last->data[0] ? p->last : NULL, p->last_pts);
}

/* The pointer moved: the bar shows; a left click on it (or just above)
 * goes to that share of the film. */
static void pointer(struct player *p, int32_t x, int32_t y, uint8_t buttons)
{
    int pressed = (buttons & 1) && !(p->buttons & 1);
    p->buttons = buttons;
    int was = bar_showing(p);
    p->bar_until = now_ms() + VPLAY_BAR_SHOW_MS;
    int32_t x0, top;
    uint32_t width;
    bar_place(p, p->width, p->height, &x0, &width, &top);
    if (pressed && !p->paused && y >= (int32_t)p->height - VPLAY_BAR_REACH && x >= x0 - VPLAY_BAR_MARGIN
        && x < x0 + (int32_t)width + VPLAY_BAR_MARGIN) {
        double target = vplay_bar_seek(x - x0, width, p->duration_ms);
        if (target >= 0)
            seek_to(p, target, 0);
    } else if (!was && p->paused) {
        draw(p, p->last->data[0] ? p->last : NULL, p->paused_position);
    }
}

/* The window's events, waiting up to `ms` (0: only looks). */
static void events(struct player *p, int ms)
{
    while (!p->stopped && taaj_window_wait(p->window, ms) > 0) {
        struct taaj_window_event event;
        if (taaj_window_event(p->window, &event) < 0) {
            p->stopped = 1;
            break;
        }
        const uint8_t *key = event.u.key.bytes;
        uint32_t length = event.u.key.length;
        switch (event.kind) {
        case TAAJ_WINDOW_CLOSE:
            p->stopped = 1;
            break;
        case TAAJ_WINDOW_KEY:
            p->bar_until = now_ms() + VPLAY_BAR_SHOW_MS;
            if (length == 1 && key[0] == 0x1b)
                p->stopped = 1;
            else if (length == 1 && key[0] == ' ')
                pause_or_play(p);
            else if (!p->paused && length == 3 && key[0] == 0x1b && key[1] == '['
                     && (key[2] == 'C' || key[2] == 'D')) {
                double target = vplay_seek_target(position(p), key[2] == 'C' ? SEEK_MS : -SEEK_MS, p->duration_ms);
                if (target < 0)
                    printf("[vplay] %s: past the end: stays\n", name);
                else
                    seek_to(p, target, 0);
            }
            break;
        case TAAJ_WINDOW_POINTER:
            pointer(p, event.u.pointer.x, event.u.pointer.y, event.u.pointer.buttons);
            break;
        case TAAJ_WINDOW_RESIZE:
            resize(p, event.u.resize.width, event.u.resize.height);
            break;
        case TAAJ_WINDOW_REDRAW:
            draw(p, p->last->data[0] ? p->last : NULL, p->last_pts);
            break;
        default:
            break;
        }
        ms = 0;
    }
}

/* More to demux now: a frame is wanted and none is queued, or the sound
 * runs low. */
static int want_packet(struct player *p)
{
    if (p->eof || p->queue_count == QUEUE_MAX || p->queue_bytes > QUEUE_BYTES_MAX)
        return 0;
    if (!p->have_frame && p->queue_count == 0 && !p->video_done)
        return 1;
    if (!p->has_sound || p->sound.pending_bytes)
        return 0;
    pthread_mutex_lock(&p->sound.lock);
    double held = ring_ms(&p->sound);
    pthread_mutex_unlock(&p->sound.lock);
    return held < RING_LOW_MS;
}

static void demux(struct player *p, AVPacket *packet, AVFrame *scratch)
{
    if (av_read_frame(p->format, packet) < 0) {
        p->eof = 1;
        if (p->has_sound) {
            avcodec_send_packet(p->sound.codec, NULL);
            sound_decode(p, scratch);
        }
        return;
    }
    if (packet->stream_index == p->stream) {
        if (queue_push(p, packet) < 0)
            p->broken++;
    } else if (p->has_sound && packet->stream_index == p->sound.stream) {
        int error = avcodec_send_packet(p->sound.codec, packet);
        if (error < 0 && error != AVERROR(EAGAIN))
            p->broken++;
        sound_decode(p, scratch);
    }
    av_packet_unref(packet);
}

/* The decoded frame shown, passed over, waited for or skipped. */
static void present(struct player *p, AVFrame *frame)
{
    double pts = frame->best_effort_timestamp != AV_NOPTS_VALUE
                     ? (double)frame->best_effort_timestamp * av_q2d(p->time_base) * 1e3
                     : p->last_pts + p->frame_ms;
    double clock = clock_now(p);
    switch (vplay_decide(clock, pts, p->frame_ms, p->first, p->skip_until)) {
    case VPLAY_SKIP:
        drop_frame(p);
        return;
    case VPLAY_WAIT: {
        double wait = clock < 0 ? LOOK_MS : pts - clock;
        events(p, wait < 1 ? 1 : wait > LOOK_MS ? LOOK_MS : (int)wait);
        return;
    }
    case VPLAY_PASS:
        p->passed++;
        p->last_pts = pts;
        drop_frame(p);
        return;
    default:
        break;
    }
    if (draw(p, frame, pts)) {
        double now = now_ms();
        if (p->first && !p->has_sound)
            p->wall_start = now - pts;
        if (!p->first && clock >= 0 && p->has_sound)
            vplay_drift_add(&p->drift, clock - pts);
        if (p->shown++ == 0)
            printf("[vplay] %s: the first frame shown\n", name);
        if (p->sought && p->first) {
            printf("[vplay] %s: the first frame after the seek: %.0f ms\n", name, pts);
            p->sought = 0;
        }
        if (p->resumed) {
            printf("[vplay] %s: the first frame after the pause: %.0f ms, %.1f ms from the clock\n", name, pts,
                   clock >= 0 ? clock - pts : 0.0);
            p->resumed = 0;
        }
        p->first = 0;
        p->last_shown_at = now;
        av_frame_unref(p->last);
        av_frame_ref(p->last, frame);
    } else {
        p->passed++;
    }
    p->last_pts = pts;
    drop_frame(p);
}

/* The sound's end: the ring sent, the card drained; how it ended against
 * the frames' time. */
static void sound_end(struct player *p)
{
    struct sound *s = &p->sound;
    pthread_mutex_lock(&s->lock);
    while (!s->failed && (s->ring_fill || s->busy))
        pthread_cond_wait(&s->changed, &s->lock);
    s->clock.ended = 1;
    double end_ms = s->clock.base_ms + s->clock.sent * 1e3 / s->rate;
    int failed = s->failed;
    pthread_mutex_unlock(&s->lock);
    if (failed)
        return;
    taaj_audio_drain(s->card);
    double heard_at = now_ms();
    struct taaj_audio_latency latency = { 0 };
    int asked = taaj_audio_latency(s->card, &latency);
    printf("[vplay] %s: sound played: %.0f samples (%.0f ms) at %d Hz, %s underrun(s)\n", name, s->sent_total,
           s->sent_total * 1e3 / s->rate, s->rate, asked < 0 ? "unknown" : latency.underruns ? "some" : "no");
    if (asked == 0 && latency.underruns)
        printf("[vplay] %s: the card's underruns: %u\n", name, latency.underruns);
    if (p->drift.count) {
        /* The last sample was due (end_ms - last_pts) after the last frame. */
        double ended = (heard_at - p->last_shown_at) - (end_ms - p->last_pts);
        printf("[vplay] %s: in step with the sound: frames shown %.1f ms from it on average, %.1f ms at most (%ld "
               "frames); the sound ended %.1f ms from the frames' time\n",
               name, p->drift.sum / (double)p->drift.count, p->drift.most, p->drift.count, ended);
    }
}

static void play(struct player *p)
{
    AVPacket *packet = av_packet_alloc();
    AVFrame *scratch = av_frame_alloc();
    if (!packet || !scratch) {
        printf("[vplay] %s: out of memory\n", name);
        p->stopped = 1;
    }
    while (!p->stopped) {
        events(p, 0);
        if (p->stopped)
            break;
        if (p->paused) {
            events(p, 100);
            continue;
        }
        if (p->has_sound) {
            sound_unpend(&p->sound);
            sound_decode(p, scratch);
            sound_check(p);
        }
        while (!p->stopped && want_packet(p))
            demux(p, packet, scratch);
        AVFrame *frame = next_frame(p);
        if (frame) {
            present(p, frame);
            continue;
        }
        if (p->video_done && (!p->has_sound || p->sound.decoder_done))
            break;
        if (p->eof || !want_packet(p))
            events(p, LOOK_MS);
    }
    if (!p->stopped) {
        if (p->has_sound)
            sound_end(p);
        printf("[vplay] %s: played to the end: %ld frames shown, %ld passed over\n", name, p->shown, p->passed);
    } else {
        printf("[vplay] %s: stopped: %ld frames shown, %ld passed over\n", name, p->shown, p->passed);
    }
    av_frame_free(&scratch);
    av_packet_free(&packet);
}

/* -c: every packet decoded, every frame and sample hashed. */
static void check(struct player *p)
{
    AVPacket *packet = av_packet_alloc();
    AVFrame *scratch = av_frame_alloc();
    if (!packet || !scratch) {
        printf("[vplay] %s: out of memory\n", name);
        return;
    }
    double began = now_ms();
    for (;;) {
        int got = av_read_frame(p->format, packet) >= 0;
        if (!got || packet->stream_index == p->stream) {
            int error = avcodec_send_packet(p->codec, got ? packet : NULL);
            if (error < 0 && error != AVERROR(EAGAIN))
                p->broken++;
            for (;;) {
                error = avcodec_receive_frame(p->codec, scratch);
                if (error == AVERROR(EAGAIN) || error == AVERROR_EOF)
                    break;
                if (error < 0 || hash(p, scratch) < 0)
                    p->broken++;
                if (error >= 0)
                    p->frames++;
                av_frame_unref(scratch);
            }
        }
        if (p->sound.codec && (!got || packet->stream_index == p->sound.stream)) {
            int error = avcodec_send_packet(p->sound.codec, got ? packet : NULL);
            if (error < 0 && error != AVERROR(EAGAIN))
                p->broken++;
            sound_decode(p, scratch);
        }
        if (!got)
            break;
        av_packet_unref(packet);
    }
    double took = now_ms() - began;
    uint8_t digest[16];
    char text[33];
    av_md5_final(p->all, digest);
    hex(digest, text);
    if (p->broken)
        printf("[vplay] %s: %ld broken packet(s) passed over\n", name, p->broken);
    printf("[vplay] %s: %ld frames, md5 of all %s, decoded in %.0f ms: %.1f frames a second\n", name, p->frames, text,
           took, took > 0 ? (double)p->frames * 1e3 / took : 0.0);
    if (p->sound.codec) {
        struct sound *s = &p->sound;
        av_md5_final(s->md5, digest);
        hex(digest, text);
        double values = s->samples * s->channels;
        double rms = 0;
        if (values > 0) {
            /* The square root by Newton's method, without libm. */
            double mean = s->squares / values;
            rms = mean > 1 ? mean : 1;
            for (int i = 0; i < 64; i++)
                rms = 0.5 * (rms + mean / rms);
        }
        printf("[vplay] %s: sound decoded: %.0f samples, md5 %s, peak %.0f, rms %.1f\n", name, s->samples, text,
               s->peak, rms);
    }
    av_frame_free(&scratch);
    av_packet_free(&packet);
}

int main(int argc, char **argv)
{
    struct player p = { .stream = -1, .wall_start = -1, .first = 1, .skip_until = -1e300, .cue_said = -1 };
    int threads = 0, option;
    const char *subtitles = NULL;
    /* A line at a time: the tests wait for lines while it plays. */
    setvbuf(stdout, NULL, _IOLBF, 0);
    while ((option = getopt(argc, argv, "cqs:t:")) != -1) {
        switch (option) {
        case 'c': p.check = 1; break;
        case 'q': p.quiet = 1; break;
        case 's': subtitles = optarg; break;
        case 't': threads = atoi(optarg); break;
        default:
            fprintf(stderr, "usage: vplay [-c [-q]] [-s SUBTITLES.srt] [-t THREADS] FILE\n");
            return 2;
        }
    }
    if (optind + 1 != argc || threads < 0 || threads > 16) {
        fprintf(stderr, "usage: vplay [-c [-q]] [-s SUBTITLES.srt] [-t THREADS] FILE\n");
        return 2;
    }
    const char *path = argv[optind];
    name = strrchr(path, '/') ? strrchr(path, '/') + 1 : path;
    av_log_set_level(AV_LOG_ERROR);

    int error = avformat_open_input(&p.format, path, NULL, NULL);
    if (error < 0) {
        say_error("cannot open it as a film", error);
        return 1;
    }
    error = avformat_find_stream_info(p.format, NULL);
    if (error < 0) {
        say_error("cannot read its streams", error);
        return 1;
    }
    const AVCodec *decoder = NULL;
    p.stream = av_find_best_stream(p.format, AVMEDIA_TYPE_VIDEO, -1, -1, &decoder, 0);
    if (p.stream < 0 || !decoder) {
        printf("[vplay] %s: no H.264, VP9 or Motion JPEG picture in it\n", name);
        return 1;
    }
    AVStream *stream = p.format->streams[p.stream];
    p.time_base = stream->time_base;
    p.codec = avcodec_alloc_context3(decoder);
    if (!p.codec || avcodec_parameters_to_context(p.codec, stream->codecpar) < 0) {
        printf("[vplay] %s: out of memory\n", name);
        return 1;
    }
    p.codec->thread_count = threads ? threads : (int)sysconf(_SC_NPROCESSORS_ONLN);
    if (p.codec->thread_count < 1 || p.codec->thread_count > 16)
        p.codec->thread_count = 1;
    error = avcodec_open2(p.codec, decoder, NULL);
    if (error < 0) {
        say_error("the decoder would not start", error);
        return 1;
    }
    AVRational rate = stream->avg_frame_rate.num && stream->avg_frame_rate.den ? stream->avg_frame_rate : stream->r_frame_rate;
    double fps = rate.num && rate.den ? av_q2d(rate) : 25.0;
    if (fps < 1 || fps > 240)
        fps = 25.0;
    p.frame_ms = 1e3 / fps;
    p.duration_ms = p.format->duration > 0 ? (double)p.format->duration / 1e3 : 0;
    const char *profile = avcodec_profile_name(decoder->id, stream->codecpar->profile);
    printf("[vplay] %s: %dx%d, %s (%s), %.2f frames a second, %s, %d thread(s)\n", name, stream->codecpar->width,
           stream->codecpar->height, decoder->name, profile ? profile : "no profile", fps, p.format->iformat->name,
           p.codec->thread_count);
    int sound = sound_open(&p);

    if (p.check) {
        p.all = av_md5_alloc();
        p.sound.md5 = av_md5_alloc();
        if (!p.all || !p.sound.md5) {
            printf("[vplay] %s: out of memory\n", name);
            return 1;
        }
        av_md5_init(p.all);
        av_md5_init(p.sound.md5);
        check(&p);
    } else {
        p.film_width = (uint32_t)stream->codecpar->width;
        p.film_height = (uint32_t)stream->codecpar->height;
        vplay_fit(p.film_width, p.film_height, VPLAY_FIT_WIDTH, VPLAY_FIT_HEIGHT, &p.width, &p.height);
        if (p.width == 0) {
            printf("[vplay] %s: a picture of no size\n", name);
            return 1;
        }
        p.frame = av_frame_alloc();
        p.last = av_frame_alloc();
        if (!p.frame || !p.last) {
            printf("[vplay] %s: out of memory\n", name);
            return 1;
        }
        p.window = taaj_window_open(name, p.width, p.height);
        if (!p.window) {
            char why[64] = "";
            taaj_window_refused(why, sizeof why);
            printf("[vplay] %s: no window (%s%s%s)\n", name, strerror(errno), why[0] ? ": " : "", why);
            return 1;
        }
        struct taaj_window_format f;
        taaj_window_format(p.window, &f);
        p.pixel = (struct vplay_format){ f.red_size, f.red_shift, f.green_size, f.green_shift, f.blue_size, f.blue_shift };
        printf("[vplay] %s: a window of %ux%u\n", name, p.width, p.height);
        subtitles_open(&p, path, subtitles);
        p.has_sound = sound && sound_start(&p);
        play(&p);
        if (p.sound.threaded) {
            pthread_mutex_lock(&p.sound.lock);
            p.sound.quit = 1;
            pthread_cond_broadcast(&p.sound.changed);
            pthread_mutex_unlock(&p.sound.lock);
            taaj_audio_stop(p.sound.card); /* a send still waiting returns */
            pthread_join(p.sound.thread, NULL);
        }
        taaj_audio_close(p.sound.card);
        taaj_window_close(p.window);
        queue_clear(&p);
        av_frame_free(&p.frame);
        av_frame_free(&p.last);
    }
    if (p.sound.formats_dropped)
        printf("[vplay] %s: %d piece(s) of sound in another format left out\n", name, p.sound.formats_dropped);
    avcodec_free_context(&p.codec);
    avcodec_free_context(&p.sound.codec);
    avformat_close_input(&p.format);
    av_free(p.buffer);
    av_free(p.all);
    av_free(p.sound.md5);
    free(p.sound.ring);
    free(p.sound.history);
    free(p.srt);
    free(p.cues);
    taaj_fonts_free(p.fonts);
    free(p.sound.convert);
    free(p.sound.pending);
    return p.broken ? 1 : 0;
}
