/* brotli-test.c - Brotli on TheTaaJ (ports/brotli, webkit-1), run in a
 * boot by tools/port-boot-test.sh with the files and nothing else,
 * beside upstream's test files (its testdata.txz, less the 12 MB
 * bb.binast and random_chunks, which has no compressed form): pairs of
 * a file and its compressed forms.
 *
 *   - the libraries are the ones built;
 *   - every compressed test file (45 of them, among them the empty
 *     file's 20 encodings and x's 5) decodes to its original: in one
 *     call (WOFF2's way) into a buffer of exactly the size, and refused
 *     into one byte less; and as a stream (libsoup's way), fed in 1009-
 *     byte pieces into a 523-byte buffer, then the same again one byte
 *     at a time for the small ones;
 *   - files compressed here, at qualities 0 to 11 and windows of 2^10
 *     to 2^24, and by the streaming encoder with flushes, decode back;
 *     a stream declaring a 2^30 window is refused unless the decoder
 *     allows large windows;
 *   - a cut stream asks for more input and never says it is done; a
 *     changed byte is refused or decodes to other bytes, never a crash;
 *     bytes after the end are left unread. */
#define PORT_TEST "brotli-test"
#include "port-test.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <brotli/decode.h>
#include <brotli/encode.h>

static uint8_t *read_file(const char *path, size_t *size) {
    FILE *f = fopen(path, "rb");
    if (!f)
        return NULL;
    size_t capacity = 1 << 16, used = 0;
    uint8_t *data = malloc(capacity);
    while (data) {
        used += fread(data + used, 1, capacity - used, f);
        if (ferror(f)) {
            free(data);
            data = NULL;
            break;
        }
        if (used < capacity)
            break;
        uint8_t *more = realloc(data, capacity * 2);
        if (!more) {
            free(data);
            data = NULL;
            break;
        }
        data = more;
        capacity *= 2;
    }
    fclose(f);
    *size = used;
    return data;
}

/* A stream decode: `in` fed `piece` bytes at a time, the output taken
 * through a buffer of `room` bytes and compared with `want` as it comes.
 * Gives 1 when the stream ended exactly with all of `want`. */
static int stream_decode(const uint8_t *in, size_t in_size, size_t piece, size_t room, const uint8_t *want,
                         size_t want_size, int large_window) {
    BrotliDecoderState *s = BrotliDecoderCreateInstance(NULL, NULL, NULL);
    if (!s)
        return 0;
    if (large_window && !BrotliDecoderSetParameter(s, BROTLI_DECODER_PARAM_LARGE_WINDOW, 1)) {
        BrotliDecoderDestroyInstance(s);
        return 0;
    }
    uint8_t *buffer = malloc(room);
    size_t fed = 0, got = 0;
    int same = buffer != NULL;
    BrotliDecoderResult r = BROTLI_DECODER_RESULT_NEEDS_MORE_INPUT;
    while (same) {
        size_t chunk = in_size - fed < piece ? in_size - fed : piece;
        const uint8_t *next_in = in + fed;
        size_t avail_in = chunk;
        do {
            uint8_t *next_out = buffer;
            size_t avail_out = room;
            r = BrotliDecoderDecompressStream(s, &avail_in, &next_in, &avail_out, &next_out, NULL);
            size_t n = room - avail_out;
            if (got + n > want_size || memcmp(buffer, want + got, n) != 0)
                same = 0;
            got += n;
        } while (same && r == BROTLI_DECODER_RESULT_NEEDS_MORE_OUTPUT);
        fed += chunk - avail_in;
        if (r != BROTLI_DECODER_RESULT_NEEDS_MORE_INPUT || fed == in_size)
            break;
    }
    int ok = same && r == BROTLI_DECODER_RESULT_SUCCESS && fed == in_size && got == want_size
             && BrotliDecoderIsFinished(s);
    free(buffer);
    BrotliDecoderDestroyInstance(s);
    return ok;
}

/* In one call, into exactly the size, and refused into one byte less. */
static int one_call(const uint8_t *in, size_t in_size, const uint8_t *want, size_t want_size) {
    /* Buffers of exactly the sizes given, so a byte written past one is
     * outside its allocation. */
    uint8_t *out = malloc(want_size ? want_size : 1);
    if (!out)
        return 0;
    size_t size = want_size;
    int ok = BrotliDecoderDecompress(in_size, in, &size, out) == BROTLI_DECODER_RESULT_SUCCESS && size == want_size
             && memcmp(out, want, want_size) == 0;
    free(out);
    if (ok && want_size > 0) {
        /* For a 1-byte original, a buffer of one byte said to hold none,
         * with a guard value that must stay. */
        out = malloc(want_size > 1 ? want_size - 1 : 1);
        if (out && want_size == 1)
            out[0] = 0xa5;
        size = want_size - 1;
        ok = out != NULL && BrotliDecoderDecompress(in_size, in, &size, out) != BROTLI_DECODER_RESULT_SUCCESS
             && (want_size > 1 || out[0] == 0xa5);
        free(out);
    }
    return ok;
}

static void version(void) {
    check(BrotliDecoderVersion() == 0x1002001);
    check(BrotliEncoderVersion() == 0x1002001);
}

static void upstream_files(void) {
    static const char *const names[] = {
        "10x10y", "64x", "alice29.txt", "asyoulik.txt", "backward65536", "compressed_file",
        "compressed_repeated", "cp1251-utf16le", "cp852-utf8", "empty", "lcet10.txt", "mapsdatazrh",
        "monkey", "plrabn12.txt", "quickfox", "quickfox_repeated", "random_org_10k.bin", "ukkonooa",
        "x", "xyzzy", "zeros", "zerosukkanooa",
    };
    int files = 0, decoded = 0, streamed = 0, bytewise = 0, bytewise_tried = 0;
    for (size_t i = 0; i < sizeof names / sizeof names[0]; i++) {
        size_t want_size = 0;
        uint8_t *want = read_file(names[i], &want_size);
        if (!want) {
            printf("%s: no %s\n", PORT_TEST, names[i]);
            files = -1000;
            continue;
        }
        /* NAME.compressed, and NAME.compressed.00 to .99 where there. */
        for (int n = -1; n < 100; n++) {
            char path[64];
            if (n < 0)
                snprintf(path, sizeof path, "%s.compressed", names[i]);
            else
                snprintf(path, sizeof path, "%s.compressed.%02d", names[i], n);
            size_t in_size = 0;
            uint8_t *in = read_file(path, &in_size);
            if (!in)
                continue;
            files++;
            int a = one_call(in, in_size, want, want_size);
            int b = stream_decode(in, in_size, 1009, 523, want, want_size, 0);
            decoded += a;
            streamed += b;
            if (in_size <= 4096) {
                bytewise_tried++;
                bytewise += stream_decode(in, in_size, 1, 1, want, want_size, 0);
            }
            if (!a || !b)
                printf("%s: %s: one call %s, stream %s\n", PORT_TEST, path, a ? "ok" : "WRONG", b ? "ok" : "WRONG");
            free(in);
        }
        free(want);
    }
    printf("%s: %d compressed files, %d decoded in one call, %d as streams, %d of %d a byte at a time\n", PORT_TEST,
           files, decoded, streamed, bytewise, bytewise_tried);
    check(files == 45);
    check(decoded == files && streamed == files);
    check(bytewise_tried == 35 && bytewise == bytewise_tried);
}

/* A stream that has not ended: all of `in` decodes to exactly `want`,
 * and the decoder asks for more. */
static int partial_decode(const uint8_t *in, size_t in_size, const uint8_t *want, size_t want_size) {
    BrotliDecoderState *s = BrotliDecoderCreateInstance(NULL, NULL, NULL);
    uint8_t *out = malloc(want_size + 4096);
    int ok = s != NULL && out != NULL;
    if (ok) {
        const uint8_t *next_in = in;
        size_t avail_in = in_size, avail_out = want_size + 4096;
        uint8_t *next_out = out;
        ok = BrotliDecoderDecompressStream(s, &avail_in, &next_in, &avail_out, &next_out, NULL)
                 == BROTLI_DECODER_RESULT_NEEDS_MORE_INPUT
             && avail_in == 0 && avail_out == 4096 && memcmp(out, want, want_size) == 0 && !BrotliDecoderIsFinished(s);
    }
    free(out);
    BrotliDecoderDestroyInstance(s);
    return ok;
}

static int round_trip(const uint8_t *data, size_t size, int quality, int lgwin) {
    size_t room = BrotliEncoderMaxCompressedSize(size);
    uint8_t *out = room ? malloc(room) : NULL;
    if (!out)
        return 0;
    size_t out_size = room;
    int ok = BrotliEncoderCompress(quality, lgwin, BROTLI_MODE_GENERIC, size, data, &out_size, out)
             && one_call(out, out_size, data, size) && stream_decode(out, out_size, 4096, 4096, data, size, 0);
    free(out);
    return ok;
}

static void compressing(void) {
    size_t text_size = 0, random_size = 0, zeros_size = 0;
    uint8_t *text = read_file("alice29.txt", &text_size);
    uint8_t *random = read_file("random_org_10k.bin", &random_size);
    uint8_t *zeros = read_file("zeros", &zeros_size);
    check(text && random && zeros && text_size > 100000 && random_size == 10000 && zeros_size == 262144);
    if (!text || !random || !zeros) {
        free(text);
        free(random);
        free(zeros);
        return;
    }
    /* Every quality on 32 KB of text; the extremes on the whole file. */
    int qualities = 0;
    for (int q = BROTLI_MIN_QUALITY; q <= BROTLI_MAX_QUALITY; q++)
        qualities += round_trip(text, 32768, q, BROTLI_DEFAULT_WINDOW);
    check(qualities == BROTLI_MAX_QUALITY - BROTLI_MIN_QUALITY + 1);
    check(round_trip(text, text_size, 1, BROTLI_MIN_WINDOW_BITS) && round_trip(text, text_size, 11, BROTLI_MAX_WINDOW_BITS));
    check(round_trip(random, random_size, 5, 16) && round_trip(zeros, zeros_size, 9, 18));
    check(round_trip(text, 0, 5, BROTLI_DEFAULT_WINDOW));

    /* Text compresses: quality 11 to under 36 % of alice29.txt (upstream's
     * alice29.txt.compressed is 32.9 %). */
    size_t room = BrotliEncoderMaxCompressedSize(text_size), packed = room;
    uint8_t *out = malloc(room);
    check(out && BrotliEncoderCompress(11, 22, BROTLI_MODE_TEXT, text_size, text, &packed, out)
          && packed * 100 < text_size * 36);

    /* The streaming encoder, 1000 bytes in at a time, a flush every
     * 10 000 (each flushed part decodable as it is), output taken in
     * 777-byte pieces. */
    BrotliEncoderState *e = BrotliEncoderCreateInstance(NULL, NULL, NULL);
    check(e != NULL && BrotliEncoderSetParameter(e, BROTLI_PARAM_QUALITY, 6)
          && BrotliEncoderSetParameter(e, BROTLI_PARAM_LGWIN, 20));
    size_t written = 0, fed = 0, flush_written = 0, flush_fed = 0;
    int flushes = 0;
    int ok = e != NULL && out != NULL;
    while (ok) {
        size_t chunk = text_size - fed < 1000 ? text_size - fed : 1000;
        BrotliEncoderOperation op = fed + chunk == text_size ? BROTLI_OPERATION_FINISH
                                    : (fed + chunk) % 10000 < 1000 ? BROTLI_OPERATION_FLUSH
                                                                    : BROTLI_OPERATION_PROCESS;
        const uint8_t *next_in = text + fed;
        size_t avail_in = chunk;
        do {
            uint8_t *next_out = out + written;
            size_t avail_out = room - written < 777 ? room - written : 777;
            size_t before = avail_out;
            if (!BrotliEncoderCompressStream(e, op, &avail_in, &next_in, &avail_out, &next_out, NULL)) {
                ok = 0;
                break;
            }
            written += before - avail_out;
            if (written == room && BrotliEncoderHasMoreOutput(e)) {
                ok = 0;
                break;
            }
        } while (avail_in > 0 || BrotliEncoderHasMoreOutput(e));
        fed += chunk;
        if (op == BROTLI_OPERATION_FLUSH && ++flushes == 5) {
            flush_written = written;
            flush_fed = fed;
        }
        if (op == BROTLI_OPERATION_FINISH)
            break;
    }
    check(ok && BrotliEncoderIsFinished(e));
    check(ok && stream_decode(out, written, 333, 4096, text, text_size, 0));
    /* What the fifth flush had written decodes, as it is, to all the
     * text given by then: what libsoup shows of a page still loading. */
    check(ok && flush_fed == 50000 && flush_written > 0 && partial_decode(out, flush_written, text, flush_fed));
    BrotliEncoderDestroyInstance(e);

    /* A stream declaring a 2^30 window (past RFC 7932's 2^24): refused
     * unless the decoder allows large windows. (Distances that large
     * would need more than 16 MiB of input; the header is checked.) */
    e = BrotliEncoderCreateInstance(NULL, NULL, NULL);
    check(e != NULL && BrotliEncoderSetParameter(e, BROTLI_PARAM_LARGE_WINDOW, 1)
          && BrotliEncoderSetParameter(e, BROTLI_PARAM_LGWIN, BROTLI_LARGE_MAX_WINDOW_BITS)
          && BrotliEncoderSetParameter(e, BROTLI_PARAM_QUALITY, 5));
    const uint8_t *next_in = text;
    size_t avail_in = text_size, avail_out = room;
    uint8_t *next_out = out;
    ok = e != NULL && out != NULL
         && BrotliEncoderCompressStream(e, BROTLI_OPERATION_FINISH, &avail_in, &next_in, &avail_out, &next_out, NULL)
         && BrotliEncoderIsFinished(e);
    check(ok);
    size_t large = room - avail_out;
    check(ok && stream_decode(out, large, 4096, 4096, text, text_size, 1));
    size_t size = text_size;
    uint8_t *back = malloc(text_size);
    check(ok && back && BrotliDecoderDecompress(large, out, &size, back) == BROTLI_DECODER_RESULT_ERROR);
    BrotliDecoderState *d = BrotliDecoderCreateInstance(NULL, NULL, NULL);
    if (d && ok) {
        next_in = out;
        avail_in = large;
        avail_out = text_size;
        next_out = back;
        check(BrotliDecoderDecompressStream(d, &avail_in, &next_in, &avail_out, &next_out, NULL)
                  == BROTLI_DECODER_RESULT_ERROR
              && BrotliDecoderGetErrorCode(d) == BROTLI_DECODER_ERROR_FORMAT_WINDOW_BITS);
    }
    BrotliDecoderDestroyInstance(d);
    BrotliEncoderDestroyInstance(e);
    free(back);
    free(out);
    free(text);
    free(random);
    free(zeros);
}

static void broken(void) {
    size_t want_size = 0, in_size = 0;
    uint8_t *want = read_file("asyoulik.txt", &want_size);
    uint8_t *in = read_file("asyoulik.txt.compressed", &in_size);
    check(want && in && in_size > 1000);
    if (!want || !in || in_size <= 1000) {
        free(want);
        free(in);
        return;
    }
    uint8_t *out = malloc(want_size + 1);
    check(out != NULL);
    if (!out) {
        free(want);
        free(in);
        return;
    }

    /* Cut in half: a stream asks for more and is not done; one call
     * fails. */
    BrotliDecoderState *s = BrotliDecoderCreateInstance(NULL, NULL, NULL);
    const uint8_t *next_in = in;
    size_t avail_in = in_size / 2, avail_out = want_size;
    uint8_t *next_out = out;
    check(s && BrotliDecoderDecompressStream(s, &avail_in, &next_in, &avail_out, &next_out, NULL)
                   == BROTLI_DECODER_RESULT_NEEDS_MORE_INPUT
          && avail_in == 0 && !BrotliDecoderIsFinished(s) && avail_out > 0
          && memcmp(out, want, want_size - avail_out) == 0);
    BrotliDecoderDestroyInstance(s);
    size_t size = want_size;
    check(BrotliDecoderDecompress(in_size / 2, in, &size, out) != BROTLI_DECODER_RESULT_SUCCESS);

    /* Each of 201 bytes (every in_size / 200th) through the stream changed in turn: refused, or
     * decoded to something else (a changed literal can still be well
     * formed), and never past the buffer. */
    uint8_t *bad = malloc(in_size);
    int refused = 0, wrong = 0, same = 0, streamed_same = 0;
    out[want_size] = 0xa5; /* a guard byte after the buffer given */
    for (size_t at = 0; bad && at < in_size; at += in_size / 200) {
        memcpy(bad, in, in_size);
        bad[at] ^= 0x5a;
        size = want_size;
        BrotliDecoderResult r = BrotliDecoderDecompress(in_size, bad, &size, out);
        if (r != BROTLI_DECODER_RESULT_SUCCESS)
            refused++;
        else if (size != want_size || memcmp(out, want, want_size) != 0)
            wrong++;
        else
            same++;
        /* libsoup's way: the stream decoder never gives the original. */
        streamed_same += stream_decode(bad, in_size, 1009, 523, want, want_size, 0);
    }
    printf("%s: changed bytes: %d refused, %d decoded to other bytes\n", PORT_TEST, refused, wrong);
    /* The file is pinned, so the counts are too. */
    check(bad != NULL && refused == 159 && wrong == 42 && same == 0 && streamed_same == 0);
    check(out[want_size] == 0xa5);
    free(bad);

    /* Bytes after the stream's end: the stream is done, they stay unread. */
    uint8_t *extra = malloc(in_size + 5);
    if (extra) {
        memcpy(extra, in, in_size);
        memcpy(extra + in_size, "MORE!", 5);
        s = BrotliDecoderCreateInstance(NULL, NULL, NULL);
        next_in = extra;
        avail_in = in_size + 5;
        avail_out = want_size;
        next_out = out;
        check(s && BrotliDecoderDecompressStream(s, &avail_in, &next_in, &avail_out, &next_out, NULL)
                       == BROTLI_DECODER_RESULT_SUCCESS
              && avail_in == 5 && next_in == extra + in_size && avail_out == 0 && BrotliDecoderIsFinished(s)
              && memcmp(out, want, want_size) == 0);
        BrotliDecoderDestroyInstance(s);
    }
    check(extra != NULL);
    free(extra);
    free(out);
    free(want);
    free(in);
}

int main(void) {
    port_start();
    version();
    upstream_files();
    compressing();
    broken();
    return port_done();
}
