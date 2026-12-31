/* libwebp-test.c - libwebp on TheTaaJ (ports/libwebp, webkit-1), run in
 * a boot by tools/port-boot-test.sh with the files and nothing else,
 * beside upstream's examples/test.webp and test_ref.ppm (that image as
 * an early dwebp decoded it):
 *
 *   - the libraries are the ones built;
 *   - test.webp decodes to known answers: its Y, U and V planes and its
 *     RGB pixels have the MD5 sums upstream's portable C code gives
 *     (worked out on the host, with libwebp's SIMD code switched off at
 *     run time), and the RGB pixels are within 1 of test_ref.ppm's
 *     (upstream's doc/tools.md says "exactly", but its YUV to RGB
 *     rounding has changed since the file was made);
 *   - the same pixels again with the filtering on a second thread,
 *     incrementally as WebKit's decoder does (WebPINewDecoder,
 *     WebPIUpdate with more of the file each time), and through
 *     WebPIAppend in small pieces;
 *   - an image with alpha encoded losslessly comes back exactly; encoded
 *     lossy, close (PSNR) with its alpha exact;
 *   - an animated file put together here chunk by chunk (VP8X, ICCP,
 *     ANIM, two ANMF frames) is read by the demuxer as written: canvas,
 *     loop count, background, each frame's place, duration, disposal
 *     and blending, its pixels and the ICC profile; and read in part,
 *     as WebKit reads a file still arriving: the first frame complete,
 *     the second not given out until it is;
 *   - written as Skia's encoder writes WebP (WebPMux putting in an ICC
 *     profile; WebPAnimEncoder), read back by the demuxer and
 *     WebPAnimDecoder: the profile, the frames, their times;
 *   - cut, broken and oversized files are refused, never a crash.
 *
 * The SIMD code used is what this machine's CPU has (SSE2 at least on
 * x86-64, SSE4.1 and AVX2 where present; Neon on AArch64): the exact
 * answers hold on each. */
#define PORT_TEST "libwebp-test"
#include "port-test.h"
#include "port-md5.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <webp/decode.h>
#include <webp/demux.h>
#include <webp/encode.h>
#include <webp/mux.h>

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

/* test_ref.ppm: "P6\n128 128\n255\n" and the RGB pixels. */
static const uint8_t *ppm_pixels(const uint8_t *ppm, size_t size, int *width, int *height) {
    int w = 0, h = 0, max = 0, used = 0;
    char header[32];
    size_t n = size < sizeof header - 1 ? size : sizeof header - 1;
    memcpy(header, ppm, n);
    header[n] = 0;
    if (sscanf(header, "P6 %d %d %d%n", &w, &h, &max, &used) != 3 || max != 255 || w <= 0 || h <= 0 || w > 4096
        || h > 4096)
        return NULL;
    used++; /* the one white-space byte after the maximum */
    if ((size_t)used + (size_t)w * h * 3 != size)
        return NULL;
    *width = w;
    *height = h;
    return ppm + used;
}

static void version(void) {
    check(WebPGetDecoderVersion() == 0x010600);
    check(WebPGetEncoderVersion() == 0x010600);
    check(WebPGetDemuxVersion() == 0x010600);
}

static int md5_is(const uint8_t *data, size_t size, const char *want) {
    struct port_md5 m;
    char hex[33];
    port_md5_init(&m);
    port_md5_update(&m, data, size);
    port_md5_hex(&m, hex);
    return strcmp(hex, want) == 0;
}

static void known_answer(const uint8_t *webp, size_t webp_size, const uint8_t *ppm, int ref_w, int ref_h) {
    size_t ref_bytes = (size_t)ref_w * ref_h * 3;

    WebPBitstreamFeatures features;
    check(WebPGetFeatures(webp, webp_size, &features) == VP8_STATUS_OK);
    check(features.width == ref_w && features.height == ref_h && !features.has_alpha && !features.has_animation
          && features.format == 1 /* lossy */);

    /* The VP8 decoder's own output, before any colour conversion. */
    int w = 0, h = 0, y_stride = 0, uv_stride = 0;
    uint8_t *u = NULL, *v = NULL;
    uint8_t *y = WebPDecodeYUV(webp, webp_size, &w, &h, &u, &v, &y_stride, &uv_stride);
    check(y != NULL && w == ref_w && h == ref_h && y_stride == ref_w && uv_stride == (ref_w + 1) / 2);
    if (y && w == ref_w && h == ref_h && y_stride == ref_w && uv_stride == (ref_w + 1) / 2) {
        size_t chroma = (size_t)uv_stride * ((ref_h + 1) / 2);
        check(md5_is(y, (size_t)ref_w * ref_h, "090f62cbba8718e044c7063fcc221ee5"));
        check(md5_is(u, chroma, "0a1641a908e406d650f9b53092498f9b"));
        check(md5_is(v, chroma, "bf24ac4da6aea4decd93669b9ac4cd12"));
    }
    WebPFree(y);

    /* RGB in one call: the known answer, and within 1 of test_ref.ppm. */
    uint8_t *ref = WebPDecodeRGB(webp, webp_size, &w, &h);
    check(ref != NULL && w == ref_w && h == ref_h);
    if (!ref || w != ref_w || h != ref_h) {
        WebPFree(ref);
        return;
    }
    check(md5_is(ref, ref_bytes, "fa80e6413781242d9cfa1a453f9d8d1c"));
    int near = 1;
    for (size_t i = 0; i < ref_bytes; i++)
        near &= ref[i] - ppm[i] <= 1 && ppm[i] - ref[i] <= 1;
    check(near);

    /* The filtering on a second thread. */
    WebPDecoderConfig config;
    check(WebPInitDecoderConfig(&config));
    config.options.use_threads = 1;
    config.output.colorspace = MODE_RGB;
    check(WebPDecode(webp, webp_size, &config) == VP8_STATUS_OK);
    check(config.output.width == ref_w && config.output.height == ref_h
          && config.output.u.RGBA.stride == ref_w * 3 && memcmp(config.output.u.RGBA.rgba, ref, ref_bytes) == 0);
    WebPFreeDecBuffer(&config.output);

    /* As WebKit's WEBPImageDecoder: into RGBA, WebPIUpdate given all
     * the file so far each time it grows - here 100 bytes at a time. */
    WebPDecBuffer buffer;
    check(WebPInitDecBuffer(&buffer));
    buffer.colorspace = MODE_RGBA;
    WebPIDecoder *decoder = WebPINewDecoder(&buffer);
    check(decoder != NULL);
    VP8StatusCode status = VP8_STATUS_SUSPENDED;
    int suspended = 0, rows_while_arriving = 0;
    for (size_t have = 100; decoder && status == VP8_STATUS_SUSPENDED; have += 100) {
        status = WebPIUpdate(decoder, webp, have < webp_size ? have : webp_size);
        if (status == VP8_STATUS_SUSPENDED) {
            suspended++;
            int last_y = 0;
            if (WebPIDecGetRGB(decoder, &last_y, NULL, NULL, NULL) != NULL && last_y > 0 && last_y < ref_h)
                rows_while_arriving = 1;
        }
    }
    check(status == VP8_STATUS_OK && suspended > 10);
    check(rows_while_arriving); /* rows were there before the end */
    int last_y = 0, width = 0, height = 0, stride = 0;
    const uint8_t *rgba = decoder ? WebPIDecGetRGB(decoder, &last_y, &width, &height, &stride) : NULL;
    int same = rgba != NULL && last_y == ref_h && width == ref_w && height == ref_h;
    for (int y = 0; same && y < ref_h; y++)
        for (int x = 0; same && x < ref_w; x++) {
            const uint8_t *p = rgba + (size_t)y * stride + x * 4, *q = ref + ((size_t)y * ref_w + x) * 3;
            same = p[0] == q[0] && p[1] == q[1] && p[2] == q[2] && p[3] == 255;
        }
    check(same);
    if (decoder)
        WebPIDelete(decoder);
    WebPFreeDecBuffer(&buffer);

    /* WebPIAppend, 37 bytes at a time. */
    decoder = WebPINewRGB(MODE_RGB, NULL, 0, 0);
    check(decoder != NULL);
    status = VP8_STATUS_SUSPENDED;
    for (size_t at = 0; decoder && at < webp_size && status == VP8_STATUS_SUSPENDED; at += 37)
        status = WebPIAppend(decoder, webp + at, webp_size - at < 37 ? webp_size - at : 37);
    rgba = decoder ? WebPIDecGetRGB(decoder, &last_y, &width, &height, &stride) : NULL;
    check(status == VP8_STATUS_OK && rgba != NULL && last_y == ref_h && stride == ref_w * 3
          && memcmp(rgba, ref, ref_bytes) == 0);
    if (decoder)
        WebPIDelete(decoder);
    WebPFree(ref);
}

/* A test picture with alpha: gradients, a sharp edge, transparency. */
static uint8_t *picture(int w, int h) {
    uint8_t *p = malloc((size_t)w * h * 4);
    if (!p)
        return NULL;
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            uint8_t *q = p + ((size_t)y * w + x) * 4;
            q[0] = (uint8_t)(x * 255 / (w - 1));
            q[1] = (uint8_t)(y * 255 / (h - 1));
            q[2] = x < w / 2 ? 40 : 200;
            q[3] = (uint8_t)((x + y) % 7 == 0 ? 0 : 128 + (x * 127) / (w - 1));
        }
    return p;
}

/* Lossless with WebPConfig's exact: the colour under transparent pixels
 * kept too (WebPEncodeLosslessRGBA may change it), so a frame decodes
 * to the same bytes. */
static size_t encode_exact(const uint8_t *rgba, int w, int h, uint8_t **out) {
    WebPConfig config;
    WebPPicture pic;
    WebPMemoryWriter writer;
    *out = NULL;
    if (!WebPConfigInit(&config) || !WebPPictureInit(&pic))
        return 0;
    config.lossless = 1;
    config.exact = 1;
    pic.use_argb = 1;
    pic.width = w;
    pic.height = h;
    WebPMemoryWriterInit(&writer);
    pic.writer = WebPMemoryWrite;
    pic.custom_ptr = &writer;
    int ok = WebPValidateConfig(&config) && WebPPictureImportRGBA(&pic, rgba, w * 4) && WebPEncode(&config, &pic);
    WebPPictureFree(&pic);
    if (!ok) {
        WebPMemoryWriterClear(&writer);
        return 0;
    }
    *out = writer.mem;
    return writer.size;
}

static void round_trips(void) {
    enum { W = 97, H = 61 };
    uint8_t *original = picture(W, H);
    check(original != NULL);
    if (!original)
        return;

    /* Lossless, exact: the same bytes back. */
    uint8_t *lossless = NULL;
    size_t lossless_size = encode_exact(original, W, H, &lossless);
    check(lossless_size > 0);
    WebPBitstreamFeatures features;
    check(WebPGetFeatures(lossless, lossless_size, &features) == VP8_STATUS_OK && features.width == W
          && features.height == H && features.has_alpha && features.format == 2 /* lossless */);
    int w = 0, h = 0;
    uint8_t *back = lossless ? WebPDecodeRGBA(lossless, lossless_size, &w, &h) : NULL;
    check(back != NULL && w == W && h == H && memcmp(back, original, (size_t)W * H * 4) == 0);
    WebPFree(back);
    WebPFree(lossless);

    /* Lossy at quality 90: close, and its alpha (lossless by default)
     * exact. */
    uint8_t *lossy = NULL;
    size_t lossy_size = WebPEncodeRGBA(original, W, H, W * 4, 90, &lossy);
    check(lossy_size > 0 && lossy != NULL);
    back = lossy ? WebPDecodeRGBA(lossy, lossy_size, &w, &h) : NULL;
    check(back != NULL && w == W && h == H);
    if (back && w == W && h == H) {
        double error = 0;
        int alpha_same = 1;
        size_t opaque = 0;
        for (size_t i = 0; i < (size_t)W * H; i++) {
            alpha_same &= back[i * 4 + 3] == original[i * 4 + 3];
            if (original[i * 4 + 3] == 0)
                continue; /* colour under a transparent pixel is free */
            for (int c = 0; c < 3; c++) {
                double d = (double)back[i * 4 + c] - original[i * 4 + c];
                error += d * d;
            }
            opaque++;
        }
        /* PSNR above 30 dB: a mean squared error under 255^2 / 10^3. */
        check(alpha_same);
        check(opaque > 0 && error / (double)(opaque * 3) < 65.0);
    }
    WebPFree(back);
    WebPFree(lossy);
    free(original);
}

/* An animated WebP put together by hand (the container's layout, from
 * upstream's doc/webp-container-spec.txt), from a lossless frame and a
 * lossy one. */
struct file {
    uint8_t *bytes;
    size_t size, capacity;
};

static void put(struct file *f, const void *data, size_t n) {
    if (!f->bytes)
        return;
    if (f->size + n > f->capacity) {
        size_t capacity = (f->size + n) * 2;
        uint8_t *more = realloc(f->bytes, capacity);
        if (!more) {
            free(f->bytes);
            f->bytes = NULL;
            return;
        }
        f->bytes = more;
        f->capacity = capacity;
    }
    memcpy(f->bytes + f->size, data, n);
    f->size += n;
}

static void put_le(struct file *f, uint32_t value, int bytes) {
    uint8_t b[4] = {(uint8_t)value, (uint8_t)(value >> 8), (uint8_t)(value >> 16), (uint8_t)(value >> 24)};
    put(f, b, (size_t)bytes);
}

static void chunk_header(struct file *f, const char *fourcc, uint32_t size) {
    put(f, fourcc, 4);
    put_le(f, size, 4);
}

static void set_le32(uint8_t *p, uint32_t value) {
    p[0] = (uint8_t)value;
    p[1] = (uint8_t)(value >> 8);
    p[2] = (uint8_t)(value >> 16);
    p[3] = (uint8_t)(value >> 24);
}

/* The image chunk of a simple WebP file (RIFF, size, WEBP, then one
 * VP8 or VP8L chunk, as the encoder writes one without alpha or a
 * lossless one): what an ANMF chunk holds. */
static int image_chunk(const uint8_t *webp, size_t size, const char *fourcc, const uint8_t **chunk, size_t *chunk_size) {
    if (size < 20 || memcmp(webp, "RIFF", 4) != 0 || memcmp(webp + 8, "WEBP", 4) != 0 || memcmp(webp + 12, fourcc, 4) != 0)
        return 0;
    uint32_t n = (uint32_t)webp[16] | (uint32_t)webp[17] << 8 | (uint32_t)webp[18] << 16 | (uint32_t)webp[19] << 24;
    if (20 + (size_t)n + (n & 1) != size)
        return 0;
    *chunk = webp + 12;
    *chunk_size = 8 + (size_t)n + (n & 1);
    return 1;
}

static const uint8_t icc[] = "not a real profile, but kept byte for byte";

static void animation(void) {
    enum { CW = 40, CH = 30, W1 = 40, H1 = 30, W2 = 20, H2 = 10, X2 = 8, Y2 = 14 };
    uint8_t *one = picture(W1, H1), *two = picture(W2, H2);
    uint8_t *webp1 = NULL, *webp2 = NULL;
    size_t size1 = one ? encode_exact(one, W1, H1, &webp1) : 0;
    /* The second frame lossy, from RGB (no alpha): a VP8 chunk in an
     * ANMF chunk, beside the first frame's VP8L. */
    uint8_t *two_rgb = two ? malloc((size_t)W2 * H2 * 3) : NULL;
    for (size_t i = 0; two_rgb && i < (size_t)W2 * H2; i++)
        memcpy(two_rgb + i * 3, two + i * 4, 3);
    size_t size2 = two_rgb ? WebPEncodeRGB(two_rgb, W2, H2, W2 * 3, 90, &webp2) : 0;
    const uint8_t *image1 = NULL, *image2 = NULL;
    size_t n1 = 0, n2 = 0;
    int have = size1 > 0 && size2 > 0 && image_chunk(webp1, size1, "VP8L", &image1, &n1)
               && image_chunk(webp2, size2, "VP8 ", &image2, &n2);
    check(have);
    struct file f = {have ? malloc(256) : NULL, 0, 256};
    put(&f, "RIFF", 4);
    put_le(&f, 0, 4); /* the size, filled in at the end */
    put(&f, "WEBP", 4);
    chunk_header(&f, "VP8X", 10);
    put_le(&f, 0x20 | 0x10 | 0x02, 1); /* ICC profile, alpha, animation */
    put_le(&f, 0, 3);
    put_le(&f, CW - 1, 3);
    put_le(&f, CH - 1, 3);
    chunk_header(&f, "ICCP", sizeof icc);
    put(&f, icc, sizeof icc);
    if (sizeof icc & 1)
        put_le(&f, 0, 1);
    chunk_header(&f, "ANIM", 6);
    put_le(&f, 0x80112233, 4); /* the background colour */
    put_le(&f, 3, 2);          /* the loop count */
    /* Frame 1: the whole canvas, 100 ms, kept, blended. */
    chunk_header(&f, "ANMF", (uint32_t)(16 + n1));
    put_le(&f, 0, 3);
    put_le(&f, 0, 3);
    put_le(&f, W1 - 1, 3);
    put_le(&f, H1 - 1, 3);
    put_le(&f, 100, 3);
    put_le(&f, 0, 1);
    put(&f, image1, n1);
    size_t second = f.size;
    /* Frame 2: at (8, 14) (offsets are stored halved), 250 ms, disposed
     * to the background, not blended. */
    chunk_header(&f, "ANMF", (uint32_t)(16 + n2));
    put_le(&f, X2 / 2, 3);
    put_le(&f, Y2 / 2, 3);
    put_le(&f, W2 - 1, 3);
    put_le(&f, H2 - 1, 3);
    put_le(&f, 250, 3);
    put_le(&f, 0x02 | 0x01, 1);
    put(&f, image2, n2);
    check(f.bytes != NULL);
    if (f.bytes) {
        set_le32(f.bytes + 4, (uint32_t)(f.size - 8));

        WebPData data = {f.bytes, f.size};
        WebPDemuxer *demux = WebPDemux(&data);
        check(demux != NULL);
        if (demux) {
            check(WebPDemuxGetI(demux, WEBP_FF_CANVAS_WIDTH) == CW && WebPDemuxGetI(demux, WEBP_FF_CANVAS_HEIGHT) == CH);
            check(WebPDemuxGetI(demux, WEBP_FF_FRAME_COUNT) == 2 && WebPDemuxGetI(demux, WEBP_FF_LOOP_COUNT) == 3);
            check(WebPDemuxGetI(demux, WEBP_FF_BACKGROUND_COLOR) == 0x80112233);
            check((WebPDemuxGetI(demux, WEBP_FF_FORMAT_FLAGS) & (ICCP_FLAG | ANIMATION_FLAG | ALPHA_FLAG))
                  == (ICCP_FLAG | ANIMATION_FLAG | ALPHA_FLAG));
            WebPChunkIterator profile;
            check(WebPDemuxGetChunk(demux, "ICCP", 1, &profile) && profile.chunk.size == sizeof icc
                  && memcmp(profile.chunk.bytes, icc, sizeof icc) == 0);
            WebPDemuxReleaseChunkIterator(&profile);

            WebPIterator it;
            check(WebPDemuxGetFrame(demux, 1, &it));
            check(it.frame_num == 1 && it.num_frames == 2 && it.x_offset == 0 && it.y_offset == 0 && it.width == W1
                  && it.height == H1 && it.duration == 100 && it.dispose_method == WEBP_MUX_DISPOSE_NONE
                  && it.blend_method == WEBP_MUX_BLEND && it.complete && it.has_alpha);
            int w = 0, h = 0;
            uint8_t *pixels = WebPDecodeRGBA(it.fragment.bytes, it.fragment.size, &w, &h);
            check(pixels != NULL && w == W1 && h == H1 && memcmp(pixels, one, (size_t)W1 * H1 * 4) == 0);
            WebPFree(pixels);
            check(WebPDemuxNextFrame(&it));
            check(it.frame_num == 2 && it.x_offset == X2 && it.y_offset == Y2 && it.width == W2 && it.height == H2
                  && it.duration == 250 && it.dispose_method == WEBP_MUX_DISPOSE_BACKGROUND
                  && it.blend_method == WEBP_MUX_NO_BLEND && it.complete);
            /* Lossy: the frame's pixels are those of the file it came from. */
            pixels = WebPDecodeRGBA(it.fragment.bytes, it.fragment.size, &w, &h);
            int w2 = 0, h2 = 0;
            uint8_t *alone = WebPDecodeRGBA(webp2, size2, &w2, &h2);
            check(pixels != NULL && alone != NULL && w == W2 && h == H2 && w2 == W2 && h2 == H2
                  && memcmp(pixels, alone, (size_t)W2 * H2 * 4) == 0);
            WebPFree(pixels);
            WebPFree(alone);
            check(!WebPDemuxNextFrame(&it));
            WebPDemuxReleaseIterator(&it);
            WebPDemuxDelete(demux);
        }

        /* Still arriving: cut in the second frame's data, as WebKit's
         * decoder calls WebPDemuxPartial while a file loads. The header
         * and the first frame are there; the second frame is not given
         * out until all of it is (libwebp's demuxer adds an animation
         * frame only once its whole ANMF chunk is there). */
        WebPDemuxState state;
        data.size = second + 8 + 16 + n2 / 2;
        demux = WebPDemuxPartial(&data, &state);
        check(demux != NULL && state == WEBP_DEMUX_PARSED_HEADER);
        if (demux) {
            check(WebPDemuxGetI(demux, WEBP_FF_CANVAS_WIDTH) == CW && WebPDemuxGetI(demux, WEBP_FF_FRAME_COUNT) == 1);
            WebPIterator it;
            check(WebPDemuxGetFrame(demux, 1, &it) && it.complete && it.fragment.size == n1);
            check(!WebPDemuxGetFrame(demux, 2, &it));
            WebPDemuxReleaseIterator(&it);
            WebPDemuxDelete(demux);
        }
        /* The whole file through the same call: done. */
        data.size = f.size;
        demux = WebPDemuxPartial(&data, &state);
        check(demux != NULL && state == WEBP_DEMUX_DONE);
        WebPDemuxDelete(demux);

        /* The second frame moved to reach past the canvas: refused. */
        f.bytes[second + 8] = (uint8_t)((CW - W2 + 2) / 2);
        demux = WebPDemux(&data);
        check(demux == NULL);
        WebPDemuxDelete(demux);
    }
    free(f.bytes);
    free(one);
    free(two);
    free(two_rgb);
    WebPFree(webp1);
    WebPFree(webp2);
}

static void broken(const uint8_t *webp, size_t size) {
    int w = 0, h = 0;
    /* Cut: refused in one call; incrementally, suspended with the rows
     * so far and not all of them. */
    check(WebPDecodeRGBA(webp, size / 2, &w, &h) == NULL);
    WebPIDecoder *decoder = WebPINewRGB(MODE_RGBA, NULL, 0, 0);
    check(decoder != NULL);
    if (decoder) {
        VP8StatusCode status = WebPIUpdate(decoder, webp, size / 2);
        int last_y = -1, height = 0;
        WebPIDecGetRGB(decoder, &last_y, NULL, &height, NULL);
        check(status == VP8_STATUS_SUSPENDED && last_y >= 0 && last_y < height);
        WebPIDelete(decoder);
    }

    /* Not WebP: RIFF and VP8 headers around text. */
    static const uint8_t junk[64] = "RIFF\x38\0\0\0WEBPVP8 \x2c\0\0\0not an image at all, just text";
    check(!WebPGetInfo(junk, sizeof junk, &w, &h) && WebPDecodeRGBA(junk, sizeof junk, &w, &h) == NULL);
    uint8_t *bad = malloc(size);
    check(bad != NULL);
    if (bad) {
        /* The RIFF size 65535 bytes more than there is. */
        memcpy(bad, webp, size);
        set_le32(bad + 4, (uint32_t)(size - 8 + 65535));
        check(WebPDecodeRGBA(bad, size, &w, &h) == NULL);
        /* The VP8 frame's start code (9d 01 2a, after "VP8 ", its size
         * and the frame tag) broken. */
        memcpy(bad, webp, size);
        check(memcmp(bad + 12, "VP8 ", 4) == 0 && bad[23] == 0x9d && bad[24] == 0x01 && bad[25] == 0x2a);
        bad[24] ^= 0xff;
        check(WebPDecodeRGBA(bad, size, &w, &h) == NULL);
        free(bad);
    }

    /* The demuxer's limit on a canvas is its area, under 2^32 pixels:
     * in a file still arriving (its RIFF size past the data, so a
     * missing frame is not yet an error), 65536 x 65536 is refused and
     * 65536 x 65535 is a header parsed, waiting for frames. */
    for (int huge = 0; huge <= 1; huge++) {
        struct file f = {malloc(64), 0, 64};
        put(&f, "RIFF", 4);
        put_le(&f, 4 + 18 + 14 + 100, 4);
        put(&f, "WEBP", 4);
        chunk_header(&f, "VP8X", 10);
        put_le(&f, 0x02, 1);
        put_le(&f, 0, 3);
        put_le(&f, 65536 - 1, 3);
        put_le(&f, huge ? 65536 - 1 : 65535 - 1, 3);
        chunk_header(&f, "ANIM", 6);
        put_le(&f, 0, 4);
        put_le(&f, 0, 2);
        check(f.bytes != NULL && f.size == 8 + 4 + 18 + 14);
        if (f.bytes) {
            WebPData data = {f.bytes, f.size};
            WebPDemuxState state;
            WebPDemuxer *demux = WebPDemuxPartial(&data, &state);
            if (huge)
                check(demux == NULL && state == WEBP_DEMUX_PARSE_ERROR);
            else
                check(demux != NULL && state == WEBP_DEMUX_PARSED_HEADER && WebPDemuxGetI(demux, WEBP_FF_CANVAS_HEIGHT) == 65535);
            WebPDemuxDelete(demux);
        }
        free(f.bytes);
    }
}

/* As Skia's encoder (SkWebpEncoderImpl.cpp) writes WebP: a still image
 * with its ICC profile put in by WebPMux, and an animation by
 * WebPAnimEncoder. The demuxer and WebPAnimDecoder read them back. */
static void skia_ways(void) {
    enum { W = 33, H = 21 };
    uint8_t *a = picture(W, H), *b = picture(W, H);
    check(a != NULL && b != NULL);
    if (!a || !b) {
        free(a);
        free(b);
        return;
    }
    /* Opaque, and the second frame changed in one corner. */
    for (size_t i = 0; i < (size_t)W * H; i++) {
        a[i * 4 + 3] = 255;
        b[i * 4 + 3] = 255;
    }
    for (int y = 0; y < 5; y++)
        for (int x = 0; x < 7; x++)
            b[((size_t)y * W + x) * 4 + 1] ^= 0x80;

    /* The still image as Skia's default: lossy, WebPConfigPreset's
     * default at quality 80, method 3, from YUV (use_argb 0); then the
     * mux given the image and the profile without copies (copy_data 0),
     * as Skia gives them. */
    WebPConfig lossy;
    WebPPicture pic;
    WebPMemoryWriter writer;
    WebPMemoryWriterInit(&writer);
    int encoded = WebPConfigPreset(&lossy, WEBP_PRESET_DEFAULT, 80) && WebPPictureInit(&pic);
    lossy.method = 3;
    pic.use_argb = 0;
    pic.width = W;
    pic.height = H;
    pic.writer = WebPMemoryWrite;
    pic.custom_ptr = &writer;
    encoded = encoded && WebPValidateConfig(&lossy) && WebPPictureImportRGBA(&pic, a, W * 4) && WebPEncode(&lossy, &pic);
    WebPPictureFree(&pic);
    check(encoded && writer.size > 0);
    uint8_t *still = writer.mem;
    size_t still_size = encoded ? writer.size : 0;
    WebPMux *mux = WebPMuxNew();
    WebPData image = {still, still_size}, profile = {icc, sizeof icc}, assembled = {NULL, 0};
    check(mux != NULL && still_size > 0 && WebPMuxSetImage(mux, &image, 0) == WEBP_MUX_OK
          && WebPMuxSetChunk(mux, "ICCP", &profile, 0) == WEBP_MUX_OK && WebPMuxAssemble(mux, &assembled) == WEBP_MUX_OK);
    WebPMuxDelete(mux);
    WebPDemuxer *demux = assembled.bytes ? WebPDemux(&assembled) : NULL;
    check(demux != NULL);
    if (demux) {
        WebPChunkIterator chunk;
        check(WebPDemuxGetChunk(demux, "ICCP", 1, &chunk) && chunk.chunk.size == sizeof icc
              && memcmp(chunk.chunk.bytes, icc, sizeof icc) == 0);
        WebPDemuxReleaseChunkIterator(&chunk);
        WebPIterator it;
        int w = 0, h = 0;
        uint8_t *pixels = NULL;
        check(WebPDemuxGetFrame(demux, 1, &it) && it.complete
              && (pixels = WebPDecodeRGBA(it.fragment.bytes, it.fragment.size, &w, &h)) != NULL && w == W && h == H);
        /* The image in the file decodes as the encoder's, pixel for pixel. */
        int w2 = 0, h2 = 0;
        uint8_t *alone = WebPDecodeRGBA(still, still_size, &w2, &h2);
        check(pixels != NULL && alone != NULL && w2 == W && h2 == H && memcmp(pixels, alone, (size_t)W * H * 4) == 0);
        WebPFree(pixels);
        WebPFree(alone);
        WebPDemuxReleaseIterator(&it);
        WebPDemuxDelete(demux);
    }
    WebPDataClear(&assembled);
    WebPMemoryWriterClear(&writer);

    /* Two frames, 100 ms and 150 ms, lossless, looping twice. */
    WebPAnimEncoderOptions options;
    WebPConfig config;
    check(WebPAnimEncoderOptionsInit(&options) && WebPConfigInit(&config));
    options.anim_params.loop_count = 2;
    config.lossless = 1;
    config.exact = 1;
    WebPAnimEncoder *encoder = WebPAnimEncoderNew(W, H, &options);
    check(encoder != NULL);
    WebPData animation = {NULL, 0};
    int ok = encoder != NULL;
    const uint8_t *frames[2] = {a, b};
    int timestamps[3] = {0, 100, 250};
    for (int i = 0; ok && i < 2; i++) {
        WebPPicture pic;
        ok = WebPPictureInit(&pic);
        pic.use_argb = 1;
        pic.width = W;
        pic.height = H;
        ok = ok && WebPPictureImportRGBA(&pic, frames[i], W * 4) && WebPAnimEncoderAdd(encoder, &pic, timestamps[i], &config);
        WebPPictureFree(&pic);
    }
    ok = ok && WebPAnimEncoderAdd(encoder, NULL, timestamps[2], NULL) && WebPAnimEncoderAssemble(encoder, &animation);
    check(ok);
    WebPAnimEncoderDelete(encoder);
    WebPAnimDecoderOptions decoder_options;
    check(WebPAnimDecoderOptionsInit(&decoder_options));
    decoder_options.color_mode = MODE_RGBA;
    WebPAnimDecoder *decoder = ok ? WebPAnimDecoderNew(&animation, &decoder_options) : NULL;
    check(decoder != NULL);
    if (decoder) {
        WebPAnimInfo info;
        check(WebPAnimDecoderGetInfo(decoder, &info) && info.canvas_width == W && info.canvas_height == H
              && info.frame_count == 2 && info.loop_count == 2);
        int shown = 0;
        for (int i = 0; i < 2; i++) {
            uint8_t *canvas = NULL;
            int timestamp = 0;
            shown += WebPAnimDecoderGetNext(decoder, &canvas, &timestamp) && timestamp == timestamps[i + 1]
                     && memcmp(canvas, frames[i], (size_t)W * H * 4) == 0;
        }
        check(shown == 2 && !WebPAnimDecoderHasMoreFrames(decoder));
        WebPAnimDecoderDelete(decoder);
    }
    WebPDataClear(&animation);
    free(a);
    free(b);
}

int main(void) {
    port_start();
    version();
    size_t webp_size = 0, ppm_size = 0;
    uint8_t *webp = read_file("test.webp", &webp_size);
    uint8_t *ppm = read_file("test_ref.ppm", &ppm_size);
    int ref_w = 0, ref_h = 0;
    const uint8_t *ref = ppm ? ppm_pixels(ppm, ppm_size, &ref_w, &ref_h) : NULL;
    check(webp != NULL && webp_size > 1000);
    check(ref != NULL && ref_w == 128 && ref_h == 128);
    if (webp && webp_size > 1000 && ref) {
        known_answer(webp, webp_size, ref, ref_w, ref_h);
        broken(webp, webp_size);
    }
    round_trips();
    animation();
    skia_ways();
    free(webp);
    free(ppm);
    return port_done();
}
