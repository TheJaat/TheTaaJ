/* libjpeg-turbo-test.c - libjpeg-turbo on TheTaaJ (ports/libjpeg-turbo,
 * webkit-1), run in a boot by tools/port-boot-test.sh with the files and
 * nothing else, beside upstream's testorig.jpg, testimgari.jpg,
 * testimgint.jpg and test1.icc:
 *
 *   - upstream's example.c (built with its main renamed) compresses its
 *     made-up image at quality 95 and decompresses testorig.jpg; each
 *     output's MD5 is upstream's known answer (its CMakeLists.txt,
 *     MD5_JPEG_EXAMPLE_COMPRESS and MD5_PPM_EXAMPLE_DECOMPRESS);
 *   - testorig.jpg decoded from memory, as WebKit does, to RGB, RGBA and
 *     BGRA: the same pixels as example.c's, alpha opaque; scaled by
 *     1/2, 1/4 and 1/8 to the sizes the library promises;
 *   - an image encoded baseline and progressive at the same quality
 *     decodes to the same pixels, the progressive one also scan by scan
 *     in buffered-image mode from a source that suspends, its data
 *     arriving 512 bytes at a time (WebKit's progressive display);
 *   - an ICC profile written into a JPEG reads back the same;
 *   - an arithmetic-coded image decodes as its Huffman-coded twin does,
 *     and encoding one is refused (WITH_ARITH_ENC=OFF:
 *     JERR_ARITH_NOTIMPL);
 *   - a file that is not a JPEG fails through the error handler, a
 *     truncated one ends with a warning, never a crash. */
#define PORT_TEST "libjpeg-turbo-test"
#include "port-md5.h"
#include "port-test.h"

#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <jerror.h>
#include <jpeglib.h>

int jpeg_example_main(int argc, char **argv);

static int same_text(const char *got, const char *expected) {
    if (strcmp(got, expected) == 0)
        return 1;
    printf("%s: got %s, expected %s\n", PORT_TEST, got, expected);
    return 0;
}

static unsigned char *read_file(const char *path, size_t *size) {
    FILE *f = fopen(path, "rb");
    if (!f)
        return NULL;
    size_t capacity = 1 << 16, used = 0;
    unsigned char *data = malloc(capacity);
    while (data) {
        size_t got = fread(data + used, 1, capacity - used, f);
        used += got;
        if (used < capacity)
            break;
        unsigned char *more = realloc(data, capacity * 2);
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

static int md5_of_file(const char *path, char out[33]) {
    size_t size;
    unsigned char *data = read_file(path, &size);
    if (!data)
        return 0;
    struct port_md5 m;
    port_md5_init(&m);
    port_md5_update(&m, data, size);
    port_md5_hex(&m, out);
    free(data);
    return 1;
}

/* An error manager that returns to the caller instead of exiting. */
struct failing {
    struct jpeg_error_mgr pub;
    jmp_buf back;
    int code;
};

static void fail_back(j_common_ptr cinfo) {
    struct failing *f = (struct failing *)cinfo->err;
    f->code = f->pub.msg_code;
    longjmp(f->back, 1);
}

static void quiet(j_common_ptr cinfo) {
    (void)cinfo;
}

/* A decoded image: its size, components and pixels. */
struct image {
    unsigned width, height, components;
    unsigned char *pixels;
    long warnings;
    int error; /* the error's message code, or 0 */
};

static void image_free(struct image *image) {
    free(image->pixels);
    image->pixels = NULL;
}

/* data decoded from memory to `space`, scaled by 1/denominator. */
static struct image decode(const unsigned char *data, size_t size, J_COLOR_SPACE space, unsigned denominator) {
    struct image image = {0, 0, 0, NULL, 0, 0};
    struct jpeg_decompress_struct cinfo;
    struct failing err;
    /* volatile: kept in memory across the longjmp. */
    unsigned char *volatile pixels = NULL;
    cinfo.err = jpeg_std_error(&err.pub);
    err.pub.error_exit = fail_back;
    err.pub.output_message = quiet;
    err.code = 0;
    if (setjmp(err.back)) {
        struct image failed = {0, 0, 0, NULL, 0, err.code};
        free(pixels);
        jpeg_destroy_decompress(&cinfo);
        return failed;
    }
    jpeg_create_decompress(&cinfo);
    jpeg_mem_src(&cinfo, data, (unsigned long)size);
    jpeg_read_header(&cinfo, TRUE);
    cinfo.out_color_space = space;
    cinfo.scale_num = 1;
    cinfo.scale_denom = denominator;
    jpeg_start_decompress(&cinfo);
    image.width = cinfo.output_width;
    image.height = cinfo.output_height;
    image.components = (unsigned)cinfo.output_components;
    size_t stride = (size_t)image.width * image.components;
    image.pixels = pixels = malloc(stride * image.height);
    if (!image.pixels) {
        jpeg_destroy_decompress(&cinfo);
        image.error = -1;
        return image;
    }
    while (cinfo.output_scanline < cinfo.output_height) {
        JSAMPROW row = image.pixels + stride * cinfo.output_scanline;
        jpeg_read_scanlines(&cinfo, &row, 1);
    }
    jpeg_finish_decompress(&cinfo);
    image.warnings = err.pub.num_warnings;
    jpeg_destroy_decompress(&cinfo);
    return image;
}

/* RGB pixels encoded at `quality`, progressive or not, with an ICC
 * profile if one is given; *out is malloc'd by the library. */
static int encode(const struct image *rgb, int quality, int progressive, int arithmetic,
                  const unsigned char *icc, unsigned icc_size, unsigned char **out, unsigned long *out_size) {
    struct jpeg_compress_struct cinfo;
    struct failing err;
    cinfo.err = jpeg_std_error(&err.pub);
    err.pub.error_exit = fail_back;
    err.pub.output_message = quiet;
    err.code = 0;
    *out = NULL;
    *out_size = 0;
    if (setjmp(err.back)) {
        jpeg_destroy_compress(&cinfo);
        free(*out);
        *out = NULL;
        return err.code;
    }
    jpeg_create_compress(&cinfo);
    jpeg_mem_dest(&cinfo, out, out_size);
    cinfo.image_width = rgb->width;
    cinfo.image_height = rgb->height;
    cinfo.input_components = 3;
    cinfo.in_color_space = JCS_RGB;
    jpeg_set_defaults(&cinfo);
    jpeg_set_quality(&cinfo, quality, TRUE);
    if (progressive)
        jpeg_simple_progression(&cinfo);
    cinfo.arith_code = arithmetic ? TRUE : FALSE;
    jpeg_start_compress(&cinfo, TRUE);
    if (icc)
        jpeg_write_icc_profile(&cinfo, icc, icc_size);
    size_t stride = (size_t)rgb->width * 3;
    while (cinfo.next_scanline < cinfo.image_height) {
        JSAMPROW row = rgb->pixels + stride * cinfo.next_scanline;
        jpeg_write_scanlines(&cinfo, &row, 1);
    }
    jpeg_finish_compress(&cinfo);
    jpeg_destroy_compress(&cinfo);
    return 0;
}

static int same_pixels(const struct image *a, const struct image *b) {
    return a->pixels && b->pixels && a->width == b->width && a->height == b->height && a->components == b->components
        && memcmp(a->pixels, b->pixels, (size_t)a->width * a->height * a->components) == 0;
}

static void example(void) {
    char *compress[] = {"example", "compress", "-q", "95", "example.jpg", NULL};
    char *decompress[] = {"example", "decompress", "testorig.jpg", "example.ppm", NULL};
    char md5[33];
    /* example.c's main ends the program itself on an error: the sums
     * are the checks. */
    jpeg_example_main(5, compress);
    check(md5_of_file("example.jpg", md5) && same_text(md5, "95d4d72e2ef127332654c2599afb47bf"));
    jpeg_example_main(4, decompress);
    check(md5_of_file("example.ppm", md5) && same_text(md5, "dea1d7bbc37e39adf628342c86096641"));
}

static void decoding(const unsigned char *jpeg, size_t jpeg_size) {
    /* example.ppm's pixels, after its header "P6\n227 149\n255\n". */
    size_t ppm_size;
    unsigned char *ppm = read_file("example.ppm", &ppm_size);
    static const char header[] = "P6\n227 149\n255\n";
    check(ppm != NULL && ppm_size == sizeof header - 1 + 227 * 149 * 3 && memcmp(ppm, header, sizeof header - 1) == 0);

    struct image rgb = decode(jpeg, jpeg_size, JCS_RGB, 1);
    check(rgb.error == 0 && rgb.width == 227 && rgb.height == 149 && rgb.components == 3);
    check(rgb.warnings == 0);
    check(ppm && rgb.pixels && ppm_size == sizeof header - 1 + (size_t)227 * 149 * 3
          && memcmp(ppm + sizeof header - 1, rgb.pixels, (size_t)227 * 149 * 3) == 0);
    free(ppm);

    /* RGBA and BGRA, WebKit's: the same colours, opaque. */
    struct image rgba = decode(jpeg, jpeg_size, JCS_EXT_RGBA, 1);
    struct image bgra = decode(jpeg, jpeg_size, JCS_EXT_BGRA, 1);
    check(rgba.error == 0 && rgba.components == 4 && rgba.width == 227 && rgba.height == 149);
    check(bgra.error == 0 && bgra.components == 4 && bgra.width == 227 && bgra.height == 149);
    int matches = rgb.pixels && rgba.pixels && bgra.pixels && rgba.components == 4 && bgra.components == 4;
    for (size_t i = 0; matches && i < (size_t)227 * 149; i++) {
        const unsigned char *p = rgb.pixels + 3 * i, *q = rgba.pixels + 4 * i, *r = bgra.pixels + 4 * i;
        matches = q[0] == p[0] && q[1] == p[1] && q[2] == p[2] && q[3] == 255
            && r[0] == p[2] && r[1] == p[1] && r[2] == p[0] && r[3] == 255;
    }
    check(matches);
    image_free(&rgba);
    image_free(&bgra);

    /* Scaled while decoding: each side divided, rounded up. */
    static const unsigned denominators[] = {2, 4, 8};
    for (int i = 0; i < 3; i++) {
        unsigned d = denominators[i];
        struct image small = decode(jpeg, jpeg_size, JCS_RGB, d);
        check(small.error == 0 && small.width == (227 + d - 1) / d && small.height == (149 + d - 1) / d);
        image_free(&small);
    }
    image_free(&rgb);
}

/* A source that has only what has "arrived" so far: it suspends at the
 * end of that, and trickle_more lets 512 more bytes arrive. */
struct trickle {
    struct jpeg_source_mgr pub;
    const unsigned char *data;
    size_t size, arrived, skip;
};

static void trickle_init(j_decompress_ptr cinfo) {
    (void)cinfo;
}

static boolean trickle_fill(j_decompress_ptr cinfo) {
    (void)cinfo;
    return FALSE; /* suspend: more must arrive first */
}

static void trickle_skip(j_decompress_ptr cinfo, long count) {
    struct trickle *t = (struct trickle *)cinfo->src;
    if (count <= 0)
        return;
    if ((size_t)count <= t->pub.bytes_in_buffer) {
        t->pub.next_input_byte += count;
        t->pub.bytes_in_buffer -= (size_t)count;
    } else {
        t->skip += (size_t)count - t->pub.bytes_in_buffer;
        t->pub.next_input_byte += t->pub.bytes_in_buffer;
        t->pub.bytes_in_buffer = 0;
    }
}

static void trickle_term(j_decompress_ptr cinfo) {
    (void)cinfo;
}

static void trickle_start(j_decompress_ptr cinfo, struct trickle *t, const unsigned char *data, size_t size) {
    t->pub.init_source = trickle_init;
    t->pub.fill_input_buffer = trickle_fill;
    t->pub.skip_input_data = trickle_skip;
    t->pub.resync_to_restart = jpeg_resync_to_restart;
    t->pub.term_source = trickle_term;
    t->data = data;
    t->size = size;
    t->arrived = size < 512 ? size : 512;
    t->skip = 0;
    t->pub.next_input_byte = data;
    t->pub.bytes_in_buffer = t->arrived;
    cinfo->src = &t->pub;
}

/* 512 more bytes arrive; 0 if everything had arrived already. */
static int trickle_more(struct trickle *t) {
    if (t->arrived == t->size)
        return 0;
    t->arrived = t->size - t->arrived < 512 ? t->size : t->arrived + 512;
    /* Sizes, not pointers: a skip may reach past the data's end. */
    size_t at = (size_t)(t->pub.next_input_byte - t->data);
    size_t left = t->arrived - at;
    size_t skip = t->skip < left ? t->skip : left;
    t->skip -= skip;
    t->pub.next_input_byte = t->data + at + skip;
    t->pub.bytes_in_buffer = left - skip;
    return 1;
}

static void progressive(const unsigned char *jpeg, size_t jpeg_size) {
    struct image rgb = decode(jpeg, jpeg_size, JCS_RGB, 1);
    check(rgb.error == 0);
    unsigned char *baseline = NULL, *prog = NULL;
    unsigned long baseline_size = 0, prog_size = 0;
    check(encode(&rgb, 85, 0, 0, NULL, 0, &baseline, &baseline_size) == 0 && baseline_size > 1000);
    check(encode(&rgb, 85, 1, 0, NULL, 0, &prog, &prog_size) == 0 && prog_size > 1000);
    check(baseline && prog && (baseline_size != prog_size || memcmp(baseline, prog, prog_size) != 0));
    /* The same coefficients, only coded differently: the same pixels. */
    struct image a = decode(baseline, baseline_size, JCS_RGB, 1);
    struct image b = decode(prog, prog_size, JCS_RGB, 1);
    check(a.error == 0 && b.error == 0 && same_pixels(&a, &b));
    /* Lossy, but close: every channel within 24 of the original. */
    int close = a.pixels && rgb.pixels && a.width == rgb.width && a.height == rgb.height;
    long total = 0;
    for (size_t i = 0; close && i < (size_t)rgb.width * rgb.height * 3; i++) {
        int difference = abs((int)a.pixels[i] - (int)rgb.pixels[i]);
        total += difference;
        close = difference <= 24;
    }
    check(close && total < (long)rgb.width * rgb.height * 3 * 3);

    /* Buffered-image mode with the data arriving 512 bytes at a time,
     * as a page shows a progressive image while it loads (libjpeg.txt's
     * loop, with a source that suspends): more than one picture shown,
     * and the last one the whole image. */
    struct jpeg_decompress_struct cinfo;
    struct failing err;
    struct trickle source;
    cinfo.err = jpeg_std_error(&err.pub);
    err.pub.error_exit = fail_back;
    err.pub.output_message = quiet;
    err.code = 0;
    jpeg_create_decompress(&cinfo);
    unsigned char *volatile pixels = NULL;
    volatile int scans = 0, ok = 0;
    if (setjmp(err.back) == 0) {
        trickle_start(&cinfo, &source, prog, prog_size);
        while (jpeg_read_header(&cinfo, TRUE) == JPEG_SUSPENDED)
            if (!trickle_more(&source))
                longjmp(err.back, 1);
        check(jpeg_has_multiple_scans(&cinfo));
        cinfo.buffered_image = TRUE;
        cinfo.out_color_space = JCS_RGB;
        while (!jpeg_start_decompress(&cinfo))
            if (!trickle_more(&source))
                longjmp(err.back, 1);
        size_t stride = (size_t)cinfo.output_width * 3;
        pixels = malloc(stride * cinfo.output_height);
        if (!pixels)
            longjmp(err.back, 1);
        int last = 0;
        while (!last) {
            int status;
            do
                status = jpeg_consume_input(&cinfo);
            while (status != JPEG_SUSPENDED && status != JPEG_REACHED_EOI);
            /* The final pass, once all is in: shows every scan. */
            last = jpeg_input_complete(&cinfo);
            while (!jpeg_start_output(&cinfo, cinfo.input_scan_number))
                if (!trickle_more(&source))
                    longjmp(err.back, 1);
            while (cinfo.output_scanline < cinfo.output_height) {
                JSAMPROW row = pixels + stride * cinfo.output_scanline;
                if (jpeg_read_scanlines(&cinfo, &row, 1) == 0 && !trickle_more(&source))
                    longjmp(err.back, 1);
            }
            while (!jpeg_finish_output(&cinfo))
                if (!trickle_more(&source))
                    longjmp(err.back, 1);
            scans++;
            if (!last && !jpeg_input_complete(&cinfo))
                trickle_more(&source);
        }
        while (!jpeg_finish_decompress(&cinfo))
            if (!trickle_more(&source))
                longjmp(err.back, 1);
        ok = 1;
    }
    jpeg_destroy_decompress(&cinfo);
    check(ok && err.code == 0);
    check(scans > 1);
    check(pixels && b.pixels && memcmp(pixels, b.pixels, (size_t)b.width * b.height * 3) == 0);
    free(pixels);
    image_free(&a);
    image_free(&b);
    free(baseline);
    free(prog);
    image_free(&rgb);
}

static void icc(const unsigned char *jpeg, size_t jpeg_size) {
    size_t profile_size;
    unsigned char *profile = read_file("test1.icc", &profile_size);
    check(profile != NULL && profile_size > 128);
    struct image rgb = decode(jpeg, jpeg_size, JCS_RGB, 1);
    unsigned char *with = NULL;
    unsigned long with_size = 0;
    check(profile && encode(&rgb, 90, 0, 0, profile, (unsigned)profile_size, &with, &with_size) == 0);

    struct jpeg_decompress_struct cinfo;
    struct failing err;
    cinfo.err = jpeg_std_error(&err.pub);
    err.pub.error_exit = fail_back;
    err.pub.output_message = quiet;
    JOCTET *read = NULL;
    unsigned read_size = 0;
    volatile int found = 0;
    jpeg_create_decompress(&cinfo);
    if (with) {
        if (setjmp(err.back) == 0) {
            jpeg_mem_src(&cinfo, with, with_size);
            jpeg_save_markers(&cinfo, JPEG_APP0 + 2, 0xFFFF);
            jpeg_read_header(&cinfo, TRUE);
            found = jpeg_read_icc_profile(&cinfo, &read, &read_size);
        }
    }
    jpeg_destroy_decompress(&cinfo);
    check(found && read_size == profile_size && memcmp(read, profile, profile_size) == 0);
    free(read);
    free(with);
    free(profile);
    image_free(&rgb);
}

static void arithmetic(void) {
    size_t ari_size, int_size;
    unsigned char *ari = read_file("testimgari.jpg", &ari_size);
    unsigned char *huff = read_file("testimgint.jpg", &int_size);
    check(ari && huff);
    if (ari && huff) {
        struct image a = decode(ari, ari_size, JCS_RGB, 1);
        struct image b = decode(huff, int_size, JCS_RGB, 1);
        check(a.error == 0 && b.error == 0 && a.width == 227 && a.height == 149);
        check(same_pixels(&a, &b));
        /* Not written here: refused, as not compiled in. */
        unsigned char *out = NULL;
        unsigned long out_size = 0;
        check(encode(&a, 75, 0, 1, NULL, 0, &out, &out_size) == JERR_ARITH_NOTIMPL);
        image_free(&a);
        image_free(&b);
    }
    free(ari);
    free(huff);
}

static void broken(const unsigned char *jpeg, size_t jpeg_size) {
    static const unsigned char garbage[] = "this is not a JPEG file, not at all";
    struct image bad = decode(garbage, sizeof garbage, JCS_RGB, 1);
    check(bad.error == JERR_NO_SOI && bad.pixels == NULL);
    /* The first half only: what is there is decoded, the rest filled,
     * and a warning says the data ended early. */
    struct image half = decode(jpeg, jpeg_size / 2, JCS_RGB, 1);
    check(half.error == 0 && half.width == 227 && half.height == 149 && half.warnings > 0);
    image_free(&half);
    /* Cut inside the header: an error, not a crash. */
    struct image header = decode(jpeg, 100, JCS_RGB, 1);
    check(header.error != 0 && header.pixels == NULL);
}

int main(void) {
    port_start();
    unlink("example.jpg");
    unlink("example.ppm");
    struct port_md5 m;
    char md5[33];
    port_md5_init(&m);
    port_md5_update(&m, "abc", 3);
    port_md5_hex(&m, md5);
    check(same_text(md5, "900150983cd24fb0d6963f7d28e17f72"));
    example();
    size_t jpeg_size;
    unsigned char *jpeg = read_file("testorig.jpg", &jpeg_size);
    check(jpeg != NULL && jpeg_size > 1000);
    if (jpeg) {
        decoding(jpeg, jpeg_size);
        progressive(jpeg, jpeg_size);
        icc(jpeg, jpeg_size);
        broken(jpeg, jpeg_size);
    }
    arithmetic();
    free(jpeg);
    unlink("example.jpg");
    unlink("example.ppm");
    return port_done();
}
