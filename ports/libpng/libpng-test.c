/* libpng-test.c - libpng on TheTaaJ (ports/libpng, webkit-1), run in a
 * boot by tools/port-boot-test.sh with the files and the right to start
 * programs (itself), beside upstream's pngtest.png and pairs of PngSuite
 * images (each basnXXXX.png and its interlaced twin ibasnXXXX.png):
 *
 *   - the library and zlib are the ones built;
 *   - upstream's pngvalid (contrib/libtests/pngvalid.c, built in with
 *     its main renamed) runs each of upstream's fourteen pngvalid tests
 *     (tests/pngvalid-*: every colour type and depth written and read,
 *     sequentially, progressively and interlaced, every transform and
 *     gamma path, --strict), each in a copy of this program started as
 *     `libpng-test pngvalid ARGUMENTS`: pngvalid keeps state in
 *     globals; and so its seven pngunknown tests (tests/pngunknown-*:
 *     each chunk of pngtest.png kept, dropped or handed on as asked,
 *     the chunks taken out by taaj.dfa among them);
 *   - each PngSuite image read by the sequential reader, and its
 *     interlaced twin fed to the progressive reader 61 bytes at a time
 *     as WebKit feeds it, give the same RGBA pixels; the 8-bit twins
 *     the same again through the simplified API;
 *   - an image written through the simplified API and one written
 *     interlaced through the low-level API read back exactly;
 *   - the chunk readers taken out (ports/libpng/taaj.dfa) skip
 *     pngtest.png's text, time and calibration chunks; with a
 *     user-chunk callback set as WebKit sets one, those chunks go to
 *     it and the image still reads;
 *   - a broken CRC, a cut file and a width beyond the limit are
 *     refused through the error handler, never a crash. */
#define PORT_TEST "libpng-test"
#include "port-test.h"

#include <setjmp.h>
#include <spawn.h>
#include <sys/wait.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <png.h>
#include <zlib.h>

int png_upstream_valid_main(int argc, char **argv);
int png_upstream_unknown_main(int argc, char **argv);

extern char **environ;

static unsigned char *read_file(const char *path, size_t *size) {
    FILE *f = fopen(path, "rb");
    if (!f)
        return NULL;
    size_t capacity = 1 << 16, used = 0;
    unsigned char *data = malloc(capacity);
    while (data) {
        used += fread(data + used, 1, capacity - used, f);
        if (ferror(f)) {
            free(data);
            data = NULL;
            break;
        }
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

static void quiet_warning(png_structp png, png_const_charp message) {
    (void)png;
    (void)message;
}

static void fail_back(png_structp png, png_const_charp message) {
    (void)message;
    png_longjmp(png, 1);
}

/* A decoded image, 8-bit RGBA. */
struct image {
    png_uint_32 width, height;
    unsigned char *pixels;
};

/* Through the simplified API, from memory. */
static int simple_decode(const unsigned char *data, size_t size, struct image *out) {
    png_image image;
    memset(&image, 0, sizeof image);
    image.version = PNG_IMAGE_VERSION;
    out->pixels = NULL;
    if (!png_image_begin_read_from_memory(&image, data, size))
        return 0;
    image.format = PNG_FORMAT_RGBA;
    out->width = image.width;
    out->height = image.height;
    out->pixels = malloc(PNG_IMAGE_SIZE(image));
    if (!out->pixels) {
        png_image_free(&image);
        return 0;
    }
    if (!png_image_finish_read(&image, NULL, out->pixels, 0, NULL)) {
        free(out->pixels);
        out->pixels = NULL;
        return 0;
    }
    return 1;
}

/* The transforms both low-level readers use: any PNG to 8-bit RGBA. */
static void to_rgba(png_structp png, png_infop info) {
    png_set_expand(png);
    png_set_strip_16(png);
    png_set_gray_to_rgb(png);
    png_set_add_alpha(png, 0xff, PNG_FILLER_AFTER);
    if (png_get_interlace_type(png, info) == PNG_INTERLACE_ADAM7)
        png_set_interlace_handling(png);
    png_read_update_info(png, info);
}

/* The sequential reader, from memory. */
struct memory {
    const unsigned char *data;
    size_t size, at;
};

static void memory_read(png_structp png, png_bytep out, size_t count) {
    struct memory *m = png_get_io_ptr(png);
    if (count > m->size - m->at)
        png_error(png, "read past the end");
    memcpy(out, m->data + m->at, count);
    m->at += count;
}

static int sequential_decode(const unsigned char *data, size_t size, struct image *out) {
    png_structp png = png_create_read_struct(PNG_LIBPNG_VER_STRING, NULL, fail_back, quiet_warning);
    png_infop info = png ? png_create_info_struct(png) : NULL;
    struct memory m = {data, size, 0};
    unsigned char *volatile pixels = NULL;
    png_bytep *volatile rows = NULL;
    out->pixels = NULL;
    if (!info) {
        png_destroy_read_struct(&png, NULL, NULL);
        return 0;
    }
    if (setjmp(png_jmpbuf(png))) {
        free(pixels);
        free(rows);
        png_destroy_read_struct(&png, &info, NULL);
        return 0;
    }
    png_set_read_fn(png, &m, memory_read);
    png_read_info(png, info);
    to_rgba(png, info);
    out->width = png_get_image_width(png, info);
    out->height = png_get_image_height(png, info);
    if (png_get_rowbytes(png, info) != (size_t)out->width * 4)
        png_error(png, "not RGBA after the transforms");
    pixels = malloc((size_t)out->width * 4 * out->height);
    rows = malloc(sizeof(png_bytep) * out->height);
    if (!pixels || !rows)
        png_error(png, "no memory");
    for (png_uint_32 y = 0; y < out->height; y++)
        rows[y] = pixels + (size_t)y * out->width * 4;
    png_read_image(png, rows);
    png_read_end(png, NULL);
    free(rows);
    out->pixels = pixels;
    png_destroy_read_struct(&png, &info, NULL);
    return 1;
}

/* The progressive reader, fed `step` bytes at a time. */
struct progress {
    struct image *out;
    int rows_seen;
    int failed;
    int ended;
};

static void progressive_info(png_structp png, png_infop info) {
    struct progress *p = png_get_progressive_ptr(png);
    to_rgba(png, info);
    p->out->width = png_get_image_width(png, info);
    p->out->height = png_get_image_height(png, info);
    if (png_get_rowbytes(png, info) != (size_t)p->out->width * 4)
        png_error(png, "not RGBA after the transforms");
    p->out->pixels = calloc((size_t)p->out->width * 4, p->out->height);
    if (!p->out->pixels)
        png_error(png, "no memory");
}

static void progressive_row(png_structp png, png_bytep row, png_uint_32 number, int pass) {
    struct progress *p = png_get_progressive_ptr(png);
    (void)pass;
    if (!row)
        return; /* no new pixels for this row in this pass */
    if (number >= p->out->height) {
        p->failed = 1;
        return;
    }
    png_progressive_combine_row(png, p->out->pixels + (size_t)number * p->out->width * 4, row);
    p->rows_seen++;
}

static void progressive_end(png_structp png, png_infop info) {
    struct progress *p = png_get_progressive_ptr(png);
    (void)info;
    p->ended = 1;
}

/* The chunks given to a user-chunk callback, as WebKit's PNG decoder
 * sets one (PNGImageDecoder.cpp: APNG's three chunks kept, the
 * callback answering 1, "handled", for every chunk it is given). */
struct chunks_seen {
    int text, time, pcal, scal, offs, known, all;
};

static int count_chunk(png_structp png, png_unknown_chunkp chunk) {
    struct chunks_seen *seen = png_get_user_chunk_ptr(png);
    const char *name = (const char *)chunk->name;
    seen->all++;
    if (memcmp(name, "tEXt", 4) == 0 || memcmp(name, "zTXt", 4) == 0 || memcmp(name, "iTXt", 4) == 0)
        seen->text++;
    else if (memcmp(name, "tIME", 4) == 0)
        seen->time++;
    else if (memcmp(name, "pCAL", 4) == 0)
        seen->pcal++;
    else if (memcmp(name, "sCAL", 4) == 0)
        seen->scal++;
    else if (memcmp(name, "oFFs", 4) == 0)
        seen->offs++;
    else if (memcmp(name, "IHDR", 4) == 0 || memcmp(name, "IDAT", 4) == 0 || memcmp(name, "IEND", 4) == 0
             || memcmp(name, "gAMA", 4) == 0 || memcmp(name, "sBIT", 4) == 0)
        seen->known++;
    return 1;
}

static int progressive_decode_seeing(const unsigned char *data, size_t size, size_t step, struct image *out,
                                     int *rows_seen, struct chunks_seen *seen) {
    png_structp png = png_create_read_struct(PNG_LIBPNG_VER_STRING, NULL, fail_back, quiet_warning);
    png_infop info = png ? png_create_info_struct(png) : NULL;
    struct progress p = {out, 0, 0, 0};
    out->pixels = NULL;
    *rows_seen = 0;
    if (!info) {
        png_destroy_read_struct(&png, NULL, NULL);
        return 0;
    }
    if (setjmp(png_jmpbuf(png))) {
        free(out->pixels);
        out->pixels = NULL;
        png_destroy_read_struct(&png, &info, NULL);
        return 0;
    }
    if (seen) {
        static const png_byte apng[] = "acTL\0fcTL\0fdAT\0";
        png_set_keep_unknown_chunks(png, PNG_HANDLE_CHUNK_NEVER, apng, 3);
        png_set_read_user_chunk_fn(png, seen, count_chunk);
    }
    png_set_progressive_read_fn(png, &p, progressive_info, progressive_row, progressive_end);
    for (size_t at = 0; at < size; at += step)
        png_process_data(png, info, (png_bytep)data + at, size - at < step ? size - at : step);
    png_destroy_read_struct(&png, &info, NULL);
    *rows_seen = p.rows_seen;
    return !p.failed && p.ended && out->pixels != NULL;
}

static int progressive_decode(const unsigned char *data, size_t size, size_t step, struct image *out, int *rows_seen) {
    return progressive_decode_seeing(data, size, step, out, rows_seen, NULL);
}

static int same_image(const struct image *a, const struct image *b) {
    return a->pixels && b->pixels && a->width == b->width && a->height == b->height
        && memcmp(a->pixels, b->pixels, (size_t)a->width * a->height * 4) == 0;
}

static void version(void) {
    check(png_access_version_number() == 10659);
    check(strcmp(png_get_libpng_ver(NULL), "1.6.59") == 0);
    check(strcmp(zlibVersion(), ZLIB_VERSION) == 0);
}

/* One of upstream's tests, in a copy of this program: `libpng-test
 * PROGRAM ARGUMENTS...`. */
static int run_upstream(const char *self, const char *program, const char *const *arguments, size_t count) {
    char *argv[16] = {(char *)self, (char *)program};
    size_t n = 2;
    for (size_t i = 0; i < count && arguments[i]; i++) {
        if (n + 1 >= sizeof argv / sizeof argv[0]) {
            printf("%s: too many arguments for %s\n", PORT_TEST, program);
            return 0;
        }
        argv[n++] = (char *)arguments[i];
    }
    argv[n] = NULL;
    pid_t child;
    int status = -1;
    if (posix_spawn(&child, self, NULL, NULL, argv, environ) == 0 && waitpid(child, &status, 0) == child
        && WIFEXITED(status) && WEXITSTATUS(status) == 0)
        return 1;
    printf("%s: failed:", PORT_TEST);
    for (size_t i = 1; i < n; i++)
        printf(" %s", argv[i]);
    printf("\n");
    return 0;
}

/* Upstream's tests/pngvalid-* and tests/pngunknown-* scripts'
 * arguments. pngunknown works out from libpng's PNG_READ_*_SUPPORTED
 * which chunks it knows, so it checks the chunks taken out too: read
 * as unknown, kept or dropped as asked. */
static void upstream(const char *self) {
    static const char *const valid[][5] = {
        {"--strict", "--gamma-16-to-8"}, {"--strict", "--gamma-alpha-mode"}, {"--strict", "--gamma-background"},
        {"--strict", "--gamma-alpha-mode", "--expand16"}, {"--strict", "--gamma-background", "--expand16"},
        {"--strict", "--gamma-transform", "--expand16"}, {"--strict", "--gamma-sbit"},
        {"--strict", "--gamma-threshold"}, {"--strict", "--gamma-transform"},
        {"--strict", "--standard", "--progressive-read", "--interlace"},
        {"--strict", "--size", "--progressive-read"}, {"--strict", "--standard", "--progressive-read"},
        {"--strict", "--standard"}, {"--strict", "--transform"},
    };
    static const char *const unknown[][10] = {
        {"--strict", "default=discard", "IDAT=save", "pngtest.png"},
        {"--strict", "default=discard", "pngtest.png"},
        {"--strict", "default=if-safe", "pngtest.png"},
        {"--strict", "bKGD=save", "cHRM=save", "gAMA=save", "all=discard", "iCCP=save", "sBIT=save", "sRGB=save",
         "eXIf=save", "pngtest.png"},
        {"--strict", "sTER=if-safe", "pngtest.png"},
        {"--strict", "default=save", "pngtest.png"},
        {"--strict", "vpAg=if-safe", "pngtest.png"},
    };
    int passed = 0;
    for (size_t i = 0; i < sizeof valid / sizeof valid[0]; i++)
        passed += run_upstream(self, "pngvalid", valid[i], 5);
    check(passed == (int)(sizeof valid / sizeof valid[0]));
    passed = 0;
    for (size_t i = 0; i < sizeof unknown / sizeof unknown[0]; i++)
        passed += run_upstream(self, "pngunknown", unknown[i], 10);
    check(passed == (int)(sizeof unknown / sizeof unknown[0]));
}

static void suite(void) {
    static const char *const names[] = {
        "basn0g08", "basn0g16", "basn2c08", "basn2c16", "basn3p08",
        "basn4a08", "basn4a16", "basn6a08", "basn6a16",
    };
    for (size_t i = 0; i < sizeof names / sizeof names[0]; i++) {
        char plain_name[32], interlaced_name[32];
        snprintf(plain_name, sizeof plain_name, "%s.png", names[i]);
        snprintf(interlaced_name, sizeof interlaced_name, "i%s.png", names[i]);
        size_t plain_size = 0, interlaced_size = 0;
        unsigned char *plain = read_file(plain_name, &plain_size);
        unsigned char *interlaced = read_file(interlaced_name, &interlaced_size);
        struct image a = {0, 0, NULL}, b = {0, 0, NULL}, c = {0, 0, NULL};
        int rows = 0;
        int ok = plain && interlaced;
        /* The low-level readers apply no gamma: the plain image read
         * sequentially and its twin progressively, 61 bytes at a time,
         * give the same pixels. */
        ok = ok && sequential_decode(plain, plain_size, &a) && a.width == 32 && a.height == 32;
        ok = ok && progressive_decode(interlaced, interlaced_size, 61, &b, &rows);
        /* Adam7: the image's rows come again in later passes, so more
         * than its 32 rows are given. */
        ok = ok && same_image(&a, &b) && rows > 32;
        /* The simplified API converts to sRGB. The twins carry no gAMA
         * (the plain images say 1.0), so an 8-bit twin is taken as sRGB
         * already and comes out as it is: the same pixels again. */
        if (strstr(names[i], "08"))
            ok = ok && simple_decode(interlaced, interlaced_size, &c) && same_image(&a, &c);
        if (!ok)
            printf("%s: %s and its interlaced twin differ (%d rows)\n", PORT_TEST, names[i], rows);
        check(ok);
        free(a.pixels);
        free(b.pixels);
        free(c.pixels);
        free(plain);
        free(interlaced);
    }
}

/* A test image: every pixel a different mix, with alpha. */
static void pattern(struct image *image, png_uint_32 width, png_uint_32 height) {
    image->width = width;
    image->height = height;
    image->pixels = malloc((size_t)width * height * 4);
    for (png_uint_32 y = 0; image->pixels && y < height; y++)
        for (png_uint_32 x = 0; x < width; x++) {
            unsigned char *p = image->pixels + ((size_t)y * width + x) * 4;
            p[0] = (unsigned char)(x * 255 / width);
            p[1] = (unsigned char)(y * 255 / height);
            p[2] = (unsigned char)((x * 7 + y * 13) & 0xff);
            p[3] = (unsigned char)(255 - ((x + y) & 0x7f));
        }
}

struct grow {
    unsigned char *data;
    size_t size, capacity;
    int failed;
};

static void grow_write(png_structp png, png_bytep data, size_t count) {
    struct grow *g = png_get_io_ptr(png);
    if (g->size + count > g->capacity) {
        size_t capacity = (g->size + count) * 2;
        unsigned char *more = realloc(g->data, capacity);
        if (!more) {
            g->failed = 1;
            png_error(png, "no memory");
        }
        g->data = more;
        g->capacity = capacity;
    }
    memcpy(g->data + g->size, data, count);
    g->size += count;
}

static void grow_flush(png_structp png) {
    (void)png;
}

static void writing(void) {
    struct image original;
    pattern(&original, 97, 61);
    check(original.pixels != NULL);
    if (!original.pixels)
        return;

    /* The simplified writer. */
    png_image image;
    memset(&image, 0, sizeof image);
    image.version = PNG_IMAGE_VERSION;
    image.width = original.width;
    image.height = original.height;
    image.format = PNG_FORMAT_RGBA;
    png_alloc_size_t size = 0;
    check(png_image_write_get_memory_size(image, size, 0, original.pixels, 0, NULL) && size > 100);
    unsigned char *encoded = size ? malloc(size) : NULL;
    check(encoded && png_image_write_to_memory(&image, encoded, &size, 0, original.pixels, 0, NULL));
    struct image back = {0, 0, NULL};
    check(encoded && simple_decode(encoded, size, &back) && same_image(&original, &back));
    free(back.pixels);
    free(encoded);

    /* The low-level writer, interlaced, read back progressively. */
    struct grow g = {NULL, 0, 0, 0};
    png_structp png = png_create_write_struct(PNG_LIBPNG_VER_STRING, NULL, fail_back, quiet_warning);
    png_infop info = png ? png_create_info_struct(png) : NULL;
    png_bytep *volatile rows = NULL;
    volatile int written = 0;
    if (info) {
        if (setjmp(png_jmpbuf(png)) == 0) {
            png_set_write_fn(png, &g, grow_write, grow_flush);
            png_set_IHDR(png, info, original.width, original.height, 8, PNG_COLOR_TYPE_RGB_ALPHA, PNG_INTERLACE_ADAM7,
                         PNG_COMPRESSION_TYPE_DEFAULT, PNG_FILTER_TYPE_DEFAULT);
            rows = malloc(sizeof(png_bytep) * original.height);
            if (!rows)
                png_error(png, "no memory");
            for (png_uint_32 y = 0; y < original.height; y++)
                rows[y] = original.pixels + (size_t)y * original.width * 4;
            png_set_rows(png, info, rows);
            png_write_png(png, info, PNG_TRANSFORM_IDENTITY, NULL);
            written = 1;
        }
    }
    free(rows);
    png_destroy_write_struct(&png, &info);
    check(written && !g.failed && g.size > 100);
    struct image again = {0, 0, NULL};
    int seen = 0;
    check(written && progressive_decode(g.data, g.size, 97, &again, &seen) && same_image(&original, &again));
    free(again.pixels);
    free(g.data);
    free(original.pixels);
}

static void skipped_chunks(void) {
    size_t size;
    unsigned char *data = read_file("pngtest.png", &size);
    check(data != NULL);
    if (!data)
        return;
    png_structp png = png_create_read_struct(PNG_LIBPNG_VER_STRING, NULL, fail_back, quiet_warning);
    png_infop info = png ? png_create_info_struct(png) : NULL;
    struct memory m = {data, size, 0};
    volatile int read = 0;
    volatile int texts = -1;
    volatile png_uint_32 has_time = 1, has_pcal = 1, has_scal = 1, has_offs = 1, has_sbit = 0, has_gama = 0;
    if (info) {
        if (setjmp(png_jmpbuf(png)) == 0) {
            png_textp text = NULL;
            png_set_read_fn(png, &m, memory_read);
            png_read_info(png, info);
            texts = png_get_text(png, info, &text, NULL);
            has_time = png_get_valid(png, info, PNG_INFO_tIME);
            has_pcal = png_get_valid(png, info, PNG_INFO_pCAL);
            has_scal = png_get_valid(png, info, PNG_INFO_sCAL);
            has_offs = png_get_valid(png, info, PNG_INFO_oFFs);
            has_sbit = png_get_valid(png, info, PNG_INFO_sBIT);
            has_gama = png_get_valid(png, info, PNG_INFO_gAMA);
            read = 1;
        }
    }
    png_destroy_read_struct(&png, &info, NULL);
    check(read);
    /* pngtest.png has tEXt, tIME, pCAL, sCAL and oFFs before its image
     * data: none read. sBIT and gAMA are. */
    check(texts == 0 && has_time == 0 && has_pcal == 0 && has_scal == 0 && has_offs == 0);
    check(has_sbit != 0 && has_gama != 0);

    /* With a user-chunk callback, as WebKit sets one: the chunks taken
     * out are given to it, as any unknown chunk, and the image still
     * reads; the chunks libpng knows are not given to it. */
    struct chunks_seen seen = {0, 0, 0, 0, 0, 0, 0};
    struct image image = {0, 0, NULL};
    int rows = 0;
    check(progressive_decode_seeing(data, size, 61, &image, &rows, &seen) && image.width == 91 && image.height == 69);
    check(seen.text >= 1 && seen.time == 1 && seen.pcal == 1 && seen.scal == 1 && seen.offs == 1 && seen.known == 0);
    free(image.pixels);
    free(data);
}

static void put32(unsigned char *p, png_uint_32 value) {
    p[0] = (unsigned char)(value >> 24);
    p[1] = (unsigned char)(value >> 16);
    p[2] = (unsigned char)(value >> 8);
    p[3] = (unsigned char)value;
}

static void broken(void) {
    size_t size;
    unsigned char *data = read_file("basn2c08.png", &size);
    check(data != NULL && size > 100);
    if (!data || size <= 100) {
        free(data);
        return;
    }
    struct image out = {0, 0, NULL};
    check(simple_decode(data, size, &out));
    free(out.pixels);

    /* The image data whole, its chunk's CRC changed: refused for the
     * CRC alone (a changed data byte would break zlib's Adler-32 too). */
    unsigned char *bad = malloc(size);
    check(bad != NULL);
    if (bad) {
        memcpy(bad, data, size);
        size_t idat = 8;
        while (idat + 8 < size && memcmp(bad + idat + 4, "IDAT", 4) != 0)
            idat += 12 + ((size_t)bad[idat] << 24 | (size_t)bad[idat + 1] << 16 | (size_t)bad[idat + 2] << 8 | bad[idat + 3]);
        size_t length = idat + 8 < size ? ((size_t)bad[idat] << 24 | (size_t)bad[idat + 1] << 16 | (size_t)bad[idat + 2] << 8 | bad[idat + 3]) : size;
        check(idat + 12 + length <= size);
        if (idat + 12 + length <= size) {
            bad[idat + 8 + length] ^= 0x01;
            check(!simple_decode(bad, size, &out) && out.pixels == NULL);
        }
        free(bad);
    }

    /* Cut in half. */
    check(!simple_decode(data, size / 2, &out) && out.pixels == NULL);

    /* A width past the limit (1 000 000, libpng's default), the file
     * otherwise whole, its IHDR's CRC made again. The same done with
     * the image's own width reads: the CRC is made right. */
    unsigned char *huge = malloc(size);
    check(huge != NULL && memcmp(data + 12, "IHDR", 4) == 0);
    if (huge) {
        memcpy(huge, data, size);
        put32(huge + 16, 32);
        put32(huge + 29, (png_uint_32)crc32(0, huge + 12, 17));
        check(simple_decode(huge, size, &out) && out.width == 32);
        free(out.pixels);
        put32(huge + 16, 2000000);
        put32(huge + 29, (png_uint_32)crc32(0, huge + 12, 17));
        check(!simple_decode(huge, size, &out) && out.pixels == NULL);
        free(huge);
    }
    free(data);
}

int main(int argc, char **argv) {
    if (argc >= 2 && strcmp(argv[1], "pngvalid") == 0)
        return png_upstream_valid_main(argc - 1, argv + 1);
    if (argc >= 2 && strcmp(argv[1], "pngunknown") == 0)
        return png_upstream_unknown_main(argc - 1, argv + 1);
    port_start();
    version();
    upstream(argc > 0 && argv[0] ? argv[0] : "libpng-test");
    suite();
    writing();
    skipped_chunks();
    broken();
    return port_done();
}
