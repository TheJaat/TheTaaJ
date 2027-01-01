/* taaj/audio.h - sound for C programs (K236, k236-video-2): taaj::audio's
 * client under C names, in libc. A program given "audio" (its manifest's
 * `uses audio`) gets a stream of its own from the audio service (mixer,
 * K47), mixed with every other program's sound - the same requests
 * Rust's `video` and `player` make. The mixer itself is not changed.
 *
 *     taaj_audio *a = taaj_audio_open();
 *     taaj_audio_start(a, 48000, 2);      16-bit, little-endian, interleaved
 *     taaj_audio_samples(a, pcm, bytes);  returns once they are queued
 *     taaj_audio_drain(a);                returns once they were heard
 *     taaj_audio_close(a);
 *
 * Pace: taaj_audio_samples returns as soon as its samples are in the
 * service's queue while that queue is short, and waits while it holds
 * its most (about 0.4 s): a program that keeps sending is kept at the
 * sound's own pace, as it is heard.
 *
 * Errors: NULL or -1, with errno - ENOENT (no sound card, or this program
 * was not given "audio"), EBUSY (too many programs play sound), ENOTSUP
 * (a rate or a number of channels the service does not take), EAGAIN
 * (the service did not answer in time), EINVAL (a NULL stream, or
 * samples not in whole frames), EIO (anything else on the way).
 *
 * Threads: a stream's calls may come from two threads at once - one
 * thread blocked in taaj_audio_samples, another calling taaj_audio_stop
 * (which ends that wait). Each request has an answer channel of its own;
 * the calls take no lock. taaj_audio_close only when no other call on
 * the stream is under way. */
#ifndef _TAAJ_AUDIO_H
#define _TAAJ_AUDIO_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TAAJ_AUDIO_CHANNELS_MAX 8 /* the service folds 5.1 and 7.1 to two */

typedef struct taaj_audio taaj_audio;

/* A stream of this program's own, from the audio service. */
taaj_audio *taaj_audio_open(void);
/* Ended, and the stream given back. NULL does nothing. */
void taaj_audio_close(taaj_audio *audio);

/* Ready to play `rate` Hz (1 to 192000), `channels` channels (1 to
 * TAAJ_AUDIO_CHANNELS_MAX), 16-bit samples. A sound already playing on
 * this stream ends first. */
int taaj_audio_start(taaj_audio *audio, uint32_t rate, unsigned channels);
/* `length` bytes of samples - whole frames of the started format - sent
 * in as many requests as they need. 0 once all are queued. */
int taaj_audio_samples(taaj_audio *audio, const void *samples, size_t length);
/* Returns once everything sent has been heard; the sound then ends. */
int taaj_audio_drain(taaj_audio *audio);
/* The sound ended now: what is queued is dropped, and a call waiting in
 * taaj_audio_samples returns. */
int taaj_audio_stop(taaj_audio *audio);

/* The card's delay (K239's LATENCY), times in microseconds: of the sound
 * playing now, else of the last one. */
struct taaj_audio_latency {
    int playing;            /* the numbers are of a sound playing now */
    uint32_t lead;          /* how far ahead of the card the driver keeps it */
    uint32_t lead_most;     /* the longest that lead was */
    uint32_t underruns;     /* the card caught up with what it was fed */
};
int taaj_audio_latency(taaj_audio *audio, struct taaj_audio_latency *out);

/* How much of this stream the card has played since its last
 * taaj_audio_start (the audio service's POSITION, K239): a player's
 * clock. `played` counts the stream's own frames as the card's DMA has
 * read them - silence the card played for it (the program fell behind,
 * or the card ran dry) is not counted, so the count stands still
 * through it; the device's own small buffer after the DMA (on QEMU's
 * codec about 21 ms) is not taken off. -1 with errno ENOTSUP if what
 * "audio" names does not answer it (a driver itself, or an older
 * service). */
struct taaj_audio_position {
    uint64_t played;        /* frames of the stream played at the card */
    uint32_t gaps;          /* times its queue ran dry while it played */
    uint32_t card_underruns; /* the driver fell behind the card */
};
int taaj_audio_position(taaj_audio *audio, struct taaj_audio_position *out);

#ifdef __cplusplus
}
#endif

#endif
