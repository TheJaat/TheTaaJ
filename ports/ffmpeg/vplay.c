/* vplay - films in H.264 and VP9 (K236, k236-video-1): an MP4, MKV or
 * WebM file decoded by FFmpeg's own decoders (tools/build-ffmpeg.sh)
 * and shown in a window, timed by the frames' times; or, with -c, every
 * frame decoded as fast as it goes and its MD5 printed, for the boot
 * test to compare with the host's FFmpeg (video-codecs-test.sh).
 *
 *   vplay [-t THREADS] FILE        play FILE in a window
 *   vplay -c [-q] [-t THREADS] FILE
 *                                  decode FILE; with -q, the total only
 *
 * The log, for tests and for the user:
 *   [vplay] NAME: 640x360, h264 (High), 25.00 frames a second, mov,mp4,m4a,3gp,3g2,mj2
 *   [vplay] NAME: frame N md5 HEX           (-c, not -q)
 *   [vplay] NAME: N frames, md5 of all HEX, decoded in T ms: F frames a second
 *   [vplay] NAME: a window of WxH            (playing)
 *   [vplay] NAME: the first frame shown
 *   [vplay] NAME: played to the end: N frames shown, M passed over
 *
 * The MD5 of a frame is that of its planes one after another, each row
 * without padding - what `ffmpeg -f framemd5` hashes for a frame, so the
 * two can be compared line by line.
 *
 * Keys in the window: Escape stops, space pauses. The file is untrusted:
 * FFmpeg's demuxers and decoders check it, and a frame larger than
 * TAAJ_WINDOW_SIZE_MAX a side, or not 4:2:0, is decoded (and hashed)
 * but not drawn. */
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/imgutils.h>
#include <libavutil/md5.h>

#include <taaj/window.h>

#include "vplay.h"

static const char *name; /* the file's name, for the log */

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

struct player {
    AVFormatContext *format;
    AVCodecContext *codec;
    int stream;
    AVRational time_base;
    double frame_ms;
    int check, quiet;
    /* -c */
    struct AVMD5 *all;
    uint8_t *buffer;
    int buffer_size;
    /* the window */
    taaj_window *window;
    struct vplay_format pixel;
    uint32_t width, height; /* the window's */
    double start, paused_at, paused_for;
    int64_t first_pts;
    int paused, stopped;
    long frames, shown, passed, broken;
};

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

/* The window's events, waiting up to `ms` (0: only looks). */
static void events(struct player *p, int ms)
{
    while (!p->stopped && taaj_window_wait(p->window, ms) > 0) {
        struct taaj_window_event event;
        if (taaj_window_event(p->window, &event) < 0) {
            p->stopped = 1;
            break;
        }
        switch (event.kind) {
        case TAAJ_WINDOW_CLOSE:
            p->stopped = 1;
            break;
        case TAAJ_WINDOW_KEY:
            if (event.u.key.length == 1 && event.u.key.bytes[0] == 0x1b)
                p->stopped = 1;
            else if (event.u.key.length == 1 && event.u.key.bytes[0] == ' ') {
                p->paused = !p->paused;
                if (p->paused)
                    p->paused_at = now_ms();
                else
                    p->paused_for += now_ms() - p->paused_at;
                printf("[vplay] %s: %s\n", name, p->paused ? "paused" : "playing again");
            }
            break;
        case TAAJ_WINDOW_RESIZE:
            /* The film keeps its size: the window is answered with it. */
            taaj_window_resize(p->window, p->width, p->height);
            taaj_window_damage(p->window, 0, 0, p->width, p->height);
            break;
        case TAAJ_WINDOW_REDRAW:
            taaj_window_damage(p->window, 0, 0, p->width, p->height);
            break;
        default:
            break;
        }
        ms = 0;
    }
}

static void show(struct player *p, const AVFrame *frame)
{
    /* When the frame is due, from the first frame's start; a pause's
     * time is taken out (paused_for). */
    double offset;
    if (frame->pts != AV_NOPTS_VALUE) {
        if (p->first_pts == AV_NOPTS_VALUE)
            p->first_pts = frame->pts;
        offset = (double)(frame->pts - p->first_pts) * av_q2d(p->time_base) * 1e3;
    } else {
        offset = (double)p->frames * p->frame_ms;
    }
    /* The clock starts at the first frame, not before the decoder's
     * first work (threads started, the first picture's references). */
    if (p->shown + p->passed == 0)
        p->start = now_ms() - offset - p->paused_for;
    for (;;) {
        events(p, 0);
        if (p->stopped)
            return;
        if (p->paused) {
            events(p, 100);
            continue;
        }
        double now = now_ms();
        double due = p->start + p->paused_for + offset;
        enum vplay_when when = vplay_when(now, due, p->frame_ms, p->shown + p->passed == 0);
        if (when == VPLAY_WAIT) {
            double wait = due - now;
            events(p, wait < 1 ? 1 : (int)wait);
            continue;
        }
        if (when == VPLAY_PASS) {
            p->passed++;
            return;
        }
        break;
    }
    if ((frame->format != AV_PIX_FMT_YUV420P && frame->format != AV_PIX_FMT_YUVJ420P)
        || frame->width > TAAJ_WINDOW_SIZE_MAX || frame->height > TAAJ_WINDOW_SIZE_MAX) {
        p->passed++;
        return;
    }
    uint32_t width, height;
    size_t stride;
    uint32_t *pixels = taaj_window_pixels(p->window, &width, &height, &stride);
    if (!pixels) {
        p->passed++;
        return;
    }
    uint32_t w = width < p->width ? width : p->width;
    uint32_t h = height < p->height ? height : p->height;
    vplay_draw420(frame->data[0], frame->linesize[0], frame->data[1], frame->linesize[1], frame->data[2],
                  frame->linesize[2], (uint32_t)frame->width, (uint32_t)frame->height, pixels, stride, w, h, &p->pixel);
    taaj_window_damage(p->window, 0, 0, w, h);
    if (p->shown++ == 0)
        printf("[vplay] %s: the first frame shown\n", name);
}

/* Every frame the decoder has ready. */
static int receive(struct player *p, AVFrame *frame)
{
    for (;;) {
        int error = avcodec_receive_frame(p->codec, frame);
        if (error == AVERROR(EAGAIN) || error == AVERROR_EOF)
            return 0;
        if (error < 0)
            return error;
        if (p->check) {
            error = hash(p, frame);
            if (error < 0) {
                av_frame_unref(frame);
                return error;
            }
        } else if (!p->stopped) {
            show(p, frame);
        }
        p->frames++;
        av_frame_unref(frame);
    }
}

static void say_error(const char *what, int error)
{
    char text[AV_ERROR_MAX_STRING_SIZE];
    av_strerror(error, text, sizeof text);
    printf("[vplay] %s: %s: %s\n", name, what, text);
}

int main(int argc, char **argv)
{
    struct player p = { .stream = -1, .first_pts = AV_NOPTS_VALUE };
    int threads = 0, option;
    /* A line at a time: the tests wait for lines while it plays. */
    setvbuf(stdout, NULL, _IOLBF, 0);
    while ((option = getopt(argc, argv, "cqt:")) != -1) {
        switch (option) {
        case 'c': p.check = 1; break;
        case 'q': p.quiet = 1; break;
        case 't': threads = atoi(optarg); break;
        default:
            fprintf(stderr, "usage: vplay [-c [-q]] [-t THREADS] FILE\n");
            return 2;
        }
    }
    if (optind + 1 != argc || threads < 0 || threads > 16) {
        fprintf(stderr, "usage: vplay [-c [-q]] [-t THREADS] FILE\n");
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
        printf("[vplay] %s: no H.264 or VP9 picture in it\n", name);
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
    const char *profile = avcodec_profile_name(decoder->id, stream->codecpar->profile);
    printf("[vplay] %s: %dx%d, %s (%s), %.2f frames a second, %s, %d thread(s)\n", name, stream->codecpar->width,
           stream->codecpar->height, decoder->name, profile ? profile : "no profile", fps, p.format->iformat->name,
           p.codec->thread_count);

    if (p.check) {
        p.all = av_md5_alloc();
        if (!p.all) {
            printf("[vplay] %s: out of memory\n", name);
            return 1;
        }
        av_md5_init(p.all);
    } else {
        vplay_fit((uint32_t)stream->codecpar->width, (uint32_t)stream->codecpar->height, VPLAY_FIT_WIDTH,
                  VPLAY_FIT_HEIGHT, &p.width, &p.height);
        if (p.width == 0) {
            printf("[vplay] %s: a picture of no size\n", name);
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
    }

    AVPacket *packet = av_packet_alloc();
    AVFrame *frame = av_frame_alloc();
    if (!packet || !frame) {
        printf("[vplay] %s: out of memory\n", name);
        return 1;
    }
    double began = now_ms();
    p.start = began;
    while (!p.stopped && av_read_frame(p.format, packet) >= 0) {
        if (packet->stream_index == p.stream) {
            error = avcodec_send_packet(p.codec, packet);
            if (error < 0 && error != AVERROR(EAGAIN))
                p.broken++;
            if (receive(&p, frame) < 0)
                p.broken++;
        }
        av_packet_unref(packet);
    }
    if (!p.stopped) {
        avcodec_send_packet(p.codec, NULL);
        if (receive(&p, frame) < 0)
            p.broken++;
    }
    double took = now_ms() - began;
    if (p.broken)
        printf("[vplay] %s: %ld broken packet(s) passed over\n", name, p.broken);
    if (p.check) {
        uint8_t digest[16];
        char text[33];
        av_md5_final(p.all, digest);
        hex(digest, text);
        printf("[vplay] %s: %ld frames, md5 of all %s, decoded in %.0f ms: %.1f frames a second\n", name, p.frames,
               text, took, took > 0 ? (double)p.frames * 1e3 / took : 0.0);
    } else {
        printf("[vplay] %s: %s: %ld frames shown, %ld passed over\n", name,
               p.stopped ? "stopped" : "played to the end", p.shown, p.passed);
        taaj_window_close(p.window);
    }
    av_frame_free(&frame);
    av_packet_free(&packet);
    avcodec_free_context(&p.codec);
    avformat_close_input(&p.format);
    av_free(p.buffer);
    av_free(p.all);
    return p.broken ? 1 : 0;
}
