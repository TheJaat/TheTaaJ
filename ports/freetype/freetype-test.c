/* freetype-test.c - FreeType on TheTaaJ (ports/freetype, webkit-1), run in
 * a boot by tools/port-boot-test.sh with the files and nothing else,
 * beside DejaVuSans.ttf (TheTaaJ's own, whole: fonts/sans) and three
 * fonts from WebKit's release: Red Hat Text Regular as WOFF and as WOFF2,
 * and FoxitSerif.pfb, which despite its name is a bare CFF font:
 *
 *   - the library is the one built: its version, its options (zlib,
 *     PNG and Brotli on; Mac fonts, VARC and HarfBuzz off) and exactly
 *     the modules ports/freetype/ftmodule.h registers; Type 1, Type 42
 *     and BDF files are refused; Skia's OT-SVG hooks are taken;
 *   - fonts made here, whose glyphs are known without FreeType: a
 *     TrueType square (clockwise, with name and post tables and a right
 *     checksum adjustment) with a weight axis (fvar, gvar), the same
 *     square as a CFF font, bare and in an OpenType wrapper, both in a
 *     collection, a COLR/CPAL colour layer and an sbix colour glyph whose
 *     PNG is written here with libpng. Each square renders to the pixels
 *     its geometry gives; the variable one widens by the delta the axis
 *     position gives (design and normalised coordinates, clamping); the
 *     layer paints its palette colour; the sbix glyph comes back as the
 *     PNG's pixels, premultiplied, and as grey without FT_LOAD_COLOR;
 *   - DejaVuSans.ttf (opened by path and from memory: the same), the CFF
 *     font and Red Hat Text: names, metrics, the character map and
 *     kerning, and twelve renders each (hinted, unhinted, auto-hinted,
 *     light, monochrome, LCD, 64 and 300 pixels, rotated, synthetic bold
 *     and oblique, stroked) with known MD5 sums, worked out on the host
 *     from the same release with the same modules and options;
 *   - DejaVuSans.ttf written here as WOFF (zlib) and WOFF2 (Brotli, null
 *     transforms) gives the TTF's tables and renders exactly as the TTF;
 *     Red Hat Text's WOFF2 (its glyf and loca transformed) gives its
 *     WOFF's other tables and renders exactly as its WOFF;
 *   - cut fonts, changed bytes in each file, and changed bytes inside the
 *     WOFF2's decompressed tables (compressed again) are refused or load
 *     and render without harm, in counts pinned on both machines; sizes
 *     no font has are refused, or held to what FreeType allows;
 *   - every allocation goes through a counting allocator: nothing is
 *     left once the library is done, and none was refused. */
#define PORT_TEST "freetype-test"
#include "port-test.h"
#include "port-md5.h"

#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <brotli/decode.h>
#include <brotli/encode.h>
#include <png.h>
#include <zlib.h>

#include <ft2build.h>
#include FT_CONFIG_OPTIONS_H
#include FT_FREETYPE_H
#include FT_GLYPH_H
#include FT_MODULE_H
#include FT_MULTIPLE_MASTERS_H
#include FT_OUTLINE_H
#include FT_STROKER_H
#include FT_SYNTHESIS_H
#include FT_TRUETYPE_TABLES_H
#include FT_ADVANCES_H
#include FT_COLOR_H
#include FT_FONT_FORMATS_H
#include FT_OTSVG_H

#if !defined(FT_CONFIG_OPTION_SYSTEM_ZLIB) || !defined(FT_CONFIG_OPTION_USE_PNG) || !defined(FT_CONFIG_OPTION_USE_BROTLI)
#error "FreeType was built without zlib, PNG or Brotli"
#endif
#if defined(FT_CONFIG_OPTION_MAC_FONTS) || defined(FT_CONFIG_OPTION_USE_HARFBUZZ)
#error "FreeType was built with Mac fonts or HarfBuzz"
#endif

/* ---- a counting allocator ---------------------------------------- */

/* Each block carries its size in front, 16 bytes so the block stays as
 * aligned as malloc's. Past LIMIT live bytes an allocation fails, as it
 * would on a machine out of memory. */
#define ALLOC_HEAD 16
#define ALLOC_LIMIT (96L * 1024 * 1024)
static long live_blocks, live_bytes, peak_bytes, refused_allocations;

static void *count_alloc(FT_Memory memory, long size) {
    (void)memory;
    if (size <= 0 || size > ALLOC_LIMIT - live_bytes) {
        refused_allocations++;
        return NULL;
    }
    unsigned char *p = malloc((size_t)size + ALLOC_HEAD);
    if (!p) {
        refused_allocations++;
        return NULL;
    }
    memcpy(p, &size, sizeof size);
    live_blocks++;
    live_bytes += size;
    if (live_bytes > peak_bytes)
        peak_bytes = live_bytes;
    return p + ALLOC_HEAD;
}

static void count_free(FT_Memory memory, void *block) {
    (void)memory;
    if (!block)
        return;
    unsigned char *p = (unsigned char *)block - ALLOC_HEAD;
    long size;
    memcpy(&size, p, sizeof size);
    live_blocks--;
    live_bytes -= size;
    free(p);
}

static void *count_realloc(FT_Memory memory, long cur_size, long new_size, void *block) {
    void *fresh = count_alloc(memory, new_size);
    if (!fresh)
        return NULL;
    if (block) {
        memcpy(fresh, block, (size_t)(cur_size < new_size ? cur_size : new_size));
        count_free(memory, block);
    }
    return fresh;
}

static struct FT_MemoryRec_ counting = {NULL, count_alloc, count_free, count_realloc};
static FT_Library lib;

/* ---- bytes ------------------------------------------------------- */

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

static uint32_t get32(const uint8_t *p) {
    return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3];
}
static unsigned get16(const uint8_t *p) {
    return (unsigned)p[0] << 8 | p[1];
}

/* A growing buffer for the fonts written here. */
struct out {
    uint8_t *data;
    size_t size, capacity;
    int failed;
};

static void put(struct out *o, const void *bytes, size_t n) {
    if (o->failed)
        return;
    if (o->size + n > o->capacity) {
        size_t capacity = o->capacity ? o->capacity : 256;
        while (capacity < o->size + n)
            capacity *= 2;
        uint8_t *more = realloc(o->data, capacity);
        if (!more) {
            o->failed = 1;
            return;
        }
        o->data = more;
        o->capacity = capacity;
    }
    memcpy(o->data + o->size, bytes, n);
    o->size += n;
}
static void put8(struct out *o, unsigned v) {
    uint8_t b = (uint8_t)v;
    put(o, &b, 1);
}
static void put16(struct out *o, unsigned v) {
    uint8_t b[2] = {(uint8_t)(v >> 8), (uint8_t)v};
    put(o, b, 2);
}
static void put32(struct out *o, uint32_t v) {
    uint8_t b[4] = {(uint8_t)(v >> 24), (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v};
    put(o, b, 4);
}
static void pad4(struct out *o) {
    while (o->size % 4)
        put8(o, 0);
}
static void set16(struct out *o, size_t at, unsigned v) {
    if (!o->failed && at + 2 <= o->size) {
        o->data[at] = (uint8_t)(v >> 8);
        o->data[at + 1] = (uint8_t)v;
    }
}

static void set32(struct out *o, size_t at, uint32_t v) {
    if (!o->failed && at + 4 <= o->size) {
        o->data[at] = (uint8_t)(v >> 24);
        o->data[at + 1] = (uint8_t)(v >> 16);
        o->data[at + 2] = (uint8_t)(v >> 8);
        o->data[at + 3] = (uint8_t)v;
    }
}

#define TAG(a, b, c, d) ((uint32_t)(a) << 24 | (uint32_t)(b) << 16 | (uint32_t)(c) << 8 | (uint32_t)(d))

/* ---- sfnt files: reading the table directory, writing one ----------- */

struct table {
    uint32_t tag, checksum;
    const uint8_t *data;
    size_t length;
};
#define MAX_TABLES 40

/* The tables of a TrueType or OpenType file, every one inside it. */
static int sfnt_tables(const uint8_t *font, size_t size, struct table *t) {
    if (size < 12)
        return -1;
    unsigned n = get16(font + 4);
    if (n == 0 || n > MAX_TABLES || 12 + 16 * (size_t)n > size)
        return -1;
    for (unsigned i = 0; i < n; i++) {
        const uint8_t *e = font + 12 + 16 * i;
        uint32_t offset = get32(e + 8), length = get32(e + 12);
        if (offset > size || length > size - offset)
            return -1;
        t[i] = (struct table){get32(e), get32(e + 4), font + offset, length};
    }
    return (int)n;
}

static uint32_t checksum(const uint8_t *p, size_t n) {
    uint32_t sum = 0;
    for (size_t i = 0; i < n; i += 4) {
        uint8_t w[4] = {0, 0, 0, 0};
        memcpy(w, p + i, n - i < 4 ? n - i : 4);
        sum += get32(w);
    }
    return sum;
}

static int by_tag(const void *a, const void *b) {
    uint32_t x = ((const struct table *)a)->tag, y = ((const struct table *)b)->tag;
    return x < y ? -1 : x > y;
}

/* An sfnt font of N tables (sorted here), each padded to 4 bytes, written
 * at the end of O. Its offsets are from the start of O: a font alone
 * starts there, and then head's checkSumAdjustment is set; a font in a
 * collection follows others, and its directory's offsets count them. */
static void sfnt_write(struct out *o, uint32_t flavor, struct table *t, int n) {
    size_t start = o->size, head = 0;
    qsort(t, (size_t)n, sizeof *t, by_tag);
    unsigned power = 1, log2 = 0;
    while (power * 2 <= (unsigned)n) {
        power *= 2;
        log2++;
    }
    put32(o, flavor);
    put16(o, (unsigned)n);
    put16(o, power * 16);
    put16(o, log2);
    put16(o, (unsigned)n * 16 - power * 16);
    size_t offset = start + 12 + 16 * (size_t)n;
    for (int i = 0; i < n; i++) {
        put32(o, t[i].tag);
        put32(o, checksum(t[i].data, t[i].length));
        put32(o, (uint32_t)offset);
        put32(o, (uint32_t)t[i].length);
        if (t[i].tag == TAG('h', 'e', 'a', 'd'))
            head = offset;
        offset += (t[i].length + 3) & ~(size_t)3;
    }
    for (int i = 0; i < n; i++) {
        put(o, t[i].data, t[i].length);
        pad4(o);
    }
    if (start == 0 && head && !o->failed && head + 12 <= o->size) {
        memset(o->data + head + 8, 0, 4);
        uint32_t adjust = 0xB1B0AFBA - checksum(o->data, o->size);
        uint8_t b[4] = {(uint8_t)(adjust >> 24), (uint8_t)(adjust >> 16), (uint8_t)(adjust >> 8), (uint8_t)adjust};
        memcpy(o->data + head + 8, b, 4);
    }
}

/* ---- fonts made here --------------------------------------------- */

/* The tables a square font needs. UNITS 1000; glyph 0 is empty, glyph 1
 * the square (100,100)-(600,600), advance 700, mapped from '!'. */
static void head_table(struct out *o, int long_loca) {
    put32(o, 0x00010000);
    put32(o, 0x00010000);    /* fontRevision */
    put32(o, 0);             /* checkSumAdjustment */
    put32(o, 0x5F0F3CF5);    /* magicNumber */
    put16(o, 0x000B);        /* baseline and lsb at 0, integer ppem */
    put16(o, 1000);          /* unitsPerEm */
    for (int i = 0; i < 4; i++)
        put32(o, 0);         /* created, modified */
    put16(o, 100);
    put16(o, 100);
    put16(o, 600);
    put16(o, 600);           /* the bounding box */
    put16(o, 0);             /* macStyle */
    put16(o, 8);             /* lowestRecPPEM */
    put16(o, 2);             /* fontDirectionHint */
    put16(o, long_loca);     /* indexToLocFormat */
    put16(o, 0);             /* glyphDataFormat */
}

static void hhea_table(struct out *o) {
    put32(o, 0x00010000);
    put16(o, 800);           /* ascender */
    put16(o, (unsigned)-200 & 0xFFFF);
    put16(o, 0);             /* lineGap */
    put16(o, 700);           /* advanceWidthMax */
    put16(o, 100);           /* minLeftSideBearing */
    put16(o, 100);           /* minRightSideBearing */
    put16(o, 600);           /* xMaxExtent */
    put16(o, 1);             /* caretSlopeRise */
    put16(o, 0);
    put16(o, 0);
    for (int i = 0; i < 4; i++)
        put16(o, 0);
    put16(o, 0);             /* metricDataFormat */
    put16(o, 2);             /* numberOfHMetrics */
}

static void hmtx_table(struct out *o) {
    put16(o, 500);
    put16(o, 0);             /* glyph 0 */
    put16(o, 700);
    put16(o, 100);           /* glyph 1 */
}

static void maxp_table(struct out *o, int truetype) {
    put32(o, truetype ? 0x00010000 : 0x00005000);
    put16(o, 2);             /* numGlyphs */
    if (!truetype)
        return;
    put16(o, 4);             /* maxPoints */
    put16(o, 1);             /* maxContours */
    put16(o, 0);
    put16(o, 0);
    put16(o, 2);             /* maxZones */
    for (int i = 0; i < 8; i++)
        put16(o, 0);
}

/* Format 4: '!' (0x21) to glyph 1. */
static void cmap_table(struct out *o) {
    put16(o, 0);
    put16(o, 1);
    put16(o, 3);
    put16(o, 1);
    put32(o, 12);            /* Windows, Unicode BMP, at 12 */
    put16(o, 4);
    put16(o, 32);            /* length */
    put16(o, 0);             /* language */
    put16(o, 4);             /* segCountX2 */
    put16(o, 4);             /* searchRange */
    put16(o, 1);             /* entrySelector */
    put16(o, 0);             /* rangeShift */
    put16(o, 0x21);
    put16(o, 0xFFFF);        /* endCode */
    put16(o, 0);
    put16(o, 0x21);
    put16(o, 0xFFFF);        /* startCode */
    put16(o, (1 - 0x21) & 0xFFFF);
    put16(o, 1);             /* idDelta */
    put16(o, 0);
    put16(o, 0);             /* idRangeOffset */
}

/* The square as a simple glyph: four on-curve points, word deltas,
 * clockwise as TrueType's outer contours are: (100,100), (100,600),
 * (600,600), (600,100). */
static void glyf_square(struct out *o) {
    static const int dx[4] = {100, 0, 500, 0}, dy[4] = {100, 500, 0, -500};
    put16(o, 1);
    put16(o, 100);
    put16(o, 100);
    put16(o, 600);
    put16(o, 600);
    put16(o, 3);             /* endPtsOfContours */
    put16(o, 0);             /* no instructions */
    for (int i = 0; i < 4; i++)
        put8(o, 0x01);       /* on curve, words */
    for (int i = 0; i < 4; i++)
        put16(o, (unsigned)dx[i] & 0xFFFF);
    for (int i = 0; i < 4; i++)
        put16(o, (unsigned)dy[i] & 0xFFFF);
}

/* name: family "Taaj Square", style "Regular", and 256 "Weight" (the
 * weight axis's name), Windows Unicode English, UTF-16BE. */
static void name_table(struct out *o) {
    static const struct {
        unsigned id;
        const char *text;
    } names[] = {{1, "Taaj Square"}, {2, "Regular"}, {256, "Weight"}};
    size_t count = sizeof names / sizeof names[0], at = 0;
    put16(o, 0);
    put16(o, (unsigned)count);
    put16(o, (unsigned)(6 + 12 * count)); /* stringOffset */
    for (size_t i = 0; i < count; i++) {
        size_t length = 2 * strlen(names[i].text);
        put16(o, 3);
        put16(o, 1);
        put16(o, 0x409);
        put16(o, names[i].id);
        put16(o, (unsigned)length);
        put16(o, (unsigned)at);
        at += length;
    }
    for (size_t i = 0; i < count; i++)
        for (const char *c = names[i].text; *c; c++)
            put16(o, (unsigned char)*c);
}

/* post, version 3: no glyph names. */
static void post_table(struct out *o) {
    put32(o, 0x00030000);
    put32(o, 0);             /* italicAngle */
    put16(o, (unsigned)-100 & 0xFFFF);
    put16(o, 50);            /* underline position, thickness */
    put32(o, 0);             /* isFixedPitch */
    for (int i = 0; i < 4; i++)
        put32(o, 0);
}

/* COLR version 0: glyph 1 drawn as one layer, itself, in palette entry 1;
 * CPAL: one palette of two colours, red and (R 50, G 100, B 200). */
static void colr_table(struct out *o) {
    put16(o, 0);
    put16(o, 1);             /* numBaseGlyphRecords */
    put32(o, 14);
    put32(o, 20);            /* the base glyph records at 14, the layers at 20 */
    put16(o, 1);             /* numLayerRecords */
    put16(o, 1);
    put16(o, 0);
    put16(o, 1);             /* glyph 1: from layer 0, one layer */
    put16(o, 1);
    put16(o, 1);             /* the layer: glyph 1, palette entry 1 */
}

static void cpal_table(struct out *o) {
    put16(o, 0);
    put16(o, 2);             /* numPaletteEntries */
    put16(o, 1);             /* numPalettes */
    put16(o, 2);             /* numColorRecords */
    put32(o, 14);            /* colorRecordsArrayOffset */
    put16(o, 0);             /* palette 0 from record 0 */
    put8(o, 0);
    put8(o, 0);
    put8(o, 255);
    put8(o, 255);            /* BGRA: red */
    put8(o, 200);
    put8(o, 100);
    put8(o, 50);
    put8(o, 255);
}

/* fvar: one axis, wght 100..400..900, no named instances. */
static void fvar_table(struct out *o) {
    put32(o, 0x00010000);
    put16(o, 16);            /* axesArrayOffset */
    put16(o, 2);
    put16(o, 1);             /* axisCount */
    put16(o, 20);            /* axisSize */
    put16(o, 0);             /* instanceCount */
    put16(o, 8);             /* instanceSize */
    put32(o, TAG('w', 'g', 'h', 't'));
    put32(o, 100u << 16);
    put32(o, 400u << 16);
    put32(o, 900u << 16);
    put16(o, 0);
    put16(o, 256);           /* axisNameID */
}

/* gvar: at wght 900 (normalised 1.0) the square's right side moves 100
 * units right; its points are all given, so nothing is inferred. */
static void gvar_table(struct out *o) {
    put16(o, 1);
    put16(o, 0);
    put16(o, 1);             /* axisCount */
    put16(o, 0);             /* sharedTupleCount */
    put32(o, 26);            /* sharedTuplesOffset: none, after the offsets */
    put16(o, 2);             /* glyphCount */
    put16(o, 0);             /* short offsets */
    put32(o, 26);            /* glyphVariationDataArrayOffset */
    put16(o, 0);
    put16(o, 0);             /* glyph 0: no data */
    size_t at = o->size;
    put16(o, 0);             /* glyph 1's end, set below */
    /* Glyph 1's variation data. */
    size_t start = o->size;
    put16(o, 1);             /* one tuple */
    put16(o, 10);            /* its data at 10 */
    size_t sized = o->size;
    put16(o, 0);             /* variationDataSize, set below */
    put16(o, 0x8000 | 0x2000); /* an embedded peak, private points */
    put16(o, 0x4000);        /* peak 1.0 */
    size_t data = o->size;
    put8(o, 4);              /* points 0, 1, 2, 3 */
    put8(o, 0x03);
    put8(o, 0);
    put8(o, 1);
    put8(o, 1);
    put8(o, 1);
    put8(o, 0x03);           /* x deltas: 0, 0, 100, 100 */
    put8(o, 0);
    put8(o, 0);
    put8(o, 100);
    put8(o, 100);
    put8(o, 0x83);           /* y deltas: four zeros */
    set16(o, sized, (unsigned)(o->size - data));
    if (o->size % 2)
        put8(o, 0);
    set16(o, at, (unsigned)((o->size - start) / 2));
}

/* A bare CFF font of two glyphs, .notdef and exclam (a format 0 charset;
 * '!' is exclam in the standard encoding), exclam the square drawn as
 * 700 100 100 rmoveto 500 500 -500 hlineto endchar (700 the width). */
static const uint8_t cff_square[] = {
    0x01, 0x00, 0x04, 0x01,                                     /* header */
    0x00, 0x01, 0x01, 0x01, 0x0B, 'T', 'a', 'a', 'j', 'S', 'q', 'u', 'a', 'r', 'e', /* Name INDEX */
    0x00, 0x01, 0x01, 0x01, 0x17,                               /* Top DICT INDEX */
    0xEF, 0xEF, 0xF8, 0xEC, 0xF8, 0xEC, 0x05,                   /*   100 100 600 600 FontBBox */
    0x1C, 0x00, 0x32, 0x0F,                                     /*   50 charset */
    0x1C, 0x00, 0x35, 0x11,                                     /*   53 CharStrings */
    0x1C, 0x00, 0x02, 0x1C, 0x00, 0x49, 0x12,                   /*   2 73 Private */
    0x00, 0x00,                                                 /* String INDEX */
    0x00, 0x00,                                                 /* Global Subr INDEX */
    0x00, 0x00, 0x02,                                           /* charset, at 50: exclam (SID 2) */
    0x00, 0x02, 0x01, 0x01, 0x02, 0x0F,                         /* CharStrings INDEX, at 53 */
    0x0E,                                                       /*   .notdef: endchar */
    0xF9, 0x50, 0xEF, 0xEF, 0x15, 0xF8, 0x88, 0xF8, 0x88, 0xFC, 0x88, 0x06, 0x0E, /* exclam */
    0x8B, 0x15,                                                 /* Private, at 73: 0 nominalWidthX */
};
_Static_assert(sizeof cff_square == 75, "the offsets above are for 75 bytes");

#define MADE_TABLES 14
struct made {
    struct out tables[MADE_TABLES + 1]; /* the one past the end is never added */
    struct table t[MADE_TABLES];
    int n;
};

static void made_add(struct made *m, uint32_t tag) {
    if (m->n == MADE_TABLES) {
        m->tables[0].failed = 1;
        return;
    }
    m->t[m->n].tag = tag;
    m->n++;
}

static void made_done(struct made *m, struct out *font, uint32_t flavor) {
    for (int i = 0; i < m->n; i++) {
        if (m->tables[i].failed)
            font->failed = 1;
        m->t[i].data = m->tables[i].data;
        m->t[i].length = m->tables[i].size;
    }
    sfnt_write(font, flavor, m->t, m->n);
    for (int i = 0; i < m->n; i++)
        free(m->tables[i].data);
}

/* TrueType: the square, with the weight axis if VARIABLE, SBIX (an sbix
 * table's bytes) if given, and COLR and CPAL if COLOUR. No OS/2 table,
 * which FreeType does not need. */
static void make_truetype(struct out *font, int variable, const struct out *sbix, int colour) {
    struct made m;
    memset(&m, 0, sizeof m);
    head_table(&m.tables[m.n], 0);
    made_add(&m, TAG('h', 'e', 'a', 'd'));
    hhea_table(&m.tables[m.n]);
    made_add(&m, TAG('h', 'h', 'e', 'a'));
    hmtx_table(&m.tables[m.n]);
    made_add(&m, TAG('h', 'm', 't', 'x'));
    maxp_table(&m.tables[m.n], 1);
    made_add(&m, TAG('m', 'a', 'x', 'p'));
    cmap_table(&m.tables[m.n]);
    made_add(&m, TAG('c', 'm', 'a', 'p'));
    glyf_square(&m.tables[m.n]);
    size_t glyph_bytes = m.tables[m.n].size;
    pad4(&m.tables[m.n]);
    made_add(&m, TAG('g', 'l', 'y', 'f'));
    struct out *loca = &m.tables[m.n];
    put16(loca, 0);
    put16(loca, 0);
    put16(loca, (unsigned)((glyph_bytes + 1) / 2));
    made_add(&m, TAG('l', 'o', 'c', 'a'));
    name_table(&m.tables[m.n]);
    made_add(&m, TAG('n', 'a', 'm', 'e'));
    post_table(&m.tables[m.n]);
    made_add(&m, TAG('p', 'o', 's', 't'));
    if (colour) {
        colr_table(&m.tables[m.n]);
        made_add(&m, TAG('C', 'O', 'L', 'R'));
        cpal_table(&m.tables[m.n]);
        made_add(&m, TAG('C', 'P', 'A', 'L'));
    }
    if (variable) {
        fvar_table(&m.tables[m.n]);
        made_add(&m, TAG('f', 'v', 'a', 'r'));
        gvar_table(&m.tables[m.n]);
        made_add(&m, TAG('g', 'v', 'a', 'r'));
    }
    if (sbix) {
        put(&m.tables[m.n], sbix->data, sbix->size);
        if (sbix->failed)
            m.tables[m.n].failed = 1;
        made_add(&m, TAG('s', 'b', 'i', 'x'));
    }
    made_done(&m, font, 0x00010000);
}

/* OpenType: the CFF font in a wrapper with the same metrics and map. */
static void make_opentype(struct out *font) {
    struct made m;
    memset(&m, 0, sizeof m);
    head_table(&m.tables[m.n], 0);
    made_add(&m, TAG('h', 'e', 'a', 'd'));
    hhea_table(&m.tables[m.n]);
    made_add(&m, TAG('h', 'h', 'e', 'a'));
    hmtx_table(&m.tables[m.n]);
    made_add(&m, TAG('h', 'm', 't', 'x'));
    maxp_table(&m.tables[m.n], 0);
    made_add(&m, TAG('m', 'a', 'x', 'p'));
    cmap_table(&m.tables[m.n]);
    made_add(&m, TAG('c', 'm', 'a', 'p'));
    name_table(&m.tables[m.n]);
    made_add(&m, TAG('n', 'a', 'm', 'e'));
    post_table(&m.tables[m.n]);
    made_add(&m, TAG('p', 'o', 's', 't'));
    put(&m.tables[m.n], cff_square, sizeof cff_square);
    made_add(&m, TAG('C', 'F', 'F', ' '));
    made_done(&m, font, TAG('O', 'T', 'T', 'O'));
}

/* The colour glyph: 4 by 3 RGBA pixels, every kind of alpha. */
#define COLOUR_W 4
#define COLOUR_H 3
static const uint8_t colour_rgba[COLOUR_H][COLOUR_W * 4] = {
    {255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255},
    {200, 100, 50, 128, 10, 20, 30, 1, 255, 255, 255, 0, 90, 180, 250, 254},
    {0, 0, 0, 255, 255, 128, 0, 64, 33, 66, 99, 200, 128, 128, 128, 127},
};

static void png_out(png_structp png, png_bytep data, png_size_t n) {
    put(png_get_io_ptr(png), data, n);
}
static void png_flush(png_structp png) {
    (void)png;
}

static int make_png(struct out *o) {
    png_structp png = png_create_write_struct(PNG_LIBPNG_VER_STRING, NULL, NULL, NULL);
    png_infop info = png ? png_create_info_struct(png) : NULL;
    if (!info) {
        png_destroy_write_struct(&png, NULL);
        return 0;
    }
    if (setjmp(png_jmpbuf(png))) {
        png_destroy_write_struct(&png, &info);
        return 0;
    }
    png_set_write_fn(png, o, png_out, png_flush);
    png_set_IHDR(png, info, COLOUR_W, COLOUR_H, 8, PNG_COLOR_TYPE_RGB_ALPHA, PNG_INTERLACE_NONE,
                 PNG_COMPRESSION_TYPE_DEFAULT, PNG_FILTER_TYPE_DEFAULT);
    png_write_info(png, info);
    for (int y = 0; y < COLOUR_H; y++)
        png_write_row(png, colour_rgba[y]);
    png_write_end(png, NULL);
    png_destroy_write_struct(&png, &info);
    return !o->failed;
}

/* sbix: one strike at 20 ppem; glyph 1 is the PNG, its origin at (1, 2). */
static void sbix_table(struct out *o, const struct out *png) {
    put16(o, 1);
    put16(o, 1);             /* flags: bit 0 set, as required */
    put32(o, 1);             /* one strike */
    put32(o, 12);            /* at 12 */
    put16(o, 20);            /* ppem */
    put16(o, 72);            /* ppi */
    put32(o, 16);
    put32(o, 16);            /* glyph 0: no data */
    put32(o, (uint32_t)(16 + 8 + png->size));
    put16(o, 1);
    put16(o, 2);             /* originOffsetX, originOffsetY */
    put32(o, TAG('p', 'n', 'g', ' '));
    put(o, png->data, png->size);
}

/* ---- the library ------------------------------------------------- */

static FT_Error svg_init(FT_Pointer *state) {
    *state = NULL;
    return 0;
}
static void svg_free(FT_Pointer *state) {
    (void)state;
}
static FT_Error svg_render(FT_GlyphSlot slot, FT_Pointer *state) {
    (void)slot;
    (void)state;
    return FT_Err_Unimplemented_Feature;
}
static FT_Error svg_preset(FT_GlyphSlot slot, FT_Bool cache, FT_Pointer *state) {
    (void)slot;
    (void)cache;
    (void)state;
    return FT_Err_Unimplemented_Feature;
}

static void library(void) {
    FT_Int major = 0, minor = 0, patch = 0;
    FT_Library_Version(lib, &major, &minor, &patch);
    check(major == 2 && minor == 15 && patch == 0);
    check(FREETYPE_MAJOR == 2 && FREETYPE_MINOR == 15 && FREETYPE_PATCH == 0);
    static const char *const kept[] = {"autofitter", "truetype", "cff", "psaux", "psnames",
                                       "pshinter", "sfnt", "smooth", "raster1", "ot-svg"};
    static const char *const left_out[] = {"type1", "t1cid", "type42", "pfr", "winfonts",
                                           "pcf", "bdf", "sdf", "bsdf", "hvf"};
    int all_kept = 1, none_left = 1;
    for (size_t i = 0; i < sizeof kept / sizeof kept[0]; i++)
        if (!FT_Get_Module(lib, kept[i])) {
            printf("freetype-test: no module %s\n", kept[i]);
            all_kept = 0;
        }
    for (size_t i = 0; i < sizeof left_out / sizeof left_out[0]; i++)
        if (FT_Get_Module(lib, left_out[i])) {
            printf("freetype-test: module %s is there\n", left_out[i]);
            none_left = 0;
        }
    check(all_kept);
    check(none_left);
    /* Skia gives OT-SVG its own renderer through these hooks. */
    static const SVG_RendererHooks hooks = {svg_init, svg_free, svg_render, svg_preset};
    check(!FT_Property_Set(lib, "ot-svg", "svg-hooks", &hooks));
}

/* ---- rendering --------------------------------------------------- */

static void md5_int(struct port_md5 *m, long v) {
    uint8_t b[4] = {(uint8_t)(v >> 24), (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v};
    port_md5_update(m, b, 4);
}

/* A bitmap's place, size, mode and pixels, row by row (only the bytes
 * the width covers; a monochrome row's unused bits masked). Gives 0 if
 * the bitmap is not one FreeType should make. */
static int md5_bitmap(struct port_md5 *m, const FT_Bitmap *b, int left, int top) {
    md5_int(m, left);
    md5_int(m, top);
    md5_int(m, (long)b->width);
    md5_int(m, (long)b->rows);
    md5_int(m, b->pixel_mode);
    size_t bytes;
    switch (b->pixel_mode) {
    case FT_PIXEL_MODE_MONO: bytes = (b->width + 7) / 8; break;
    case FT_PIXEL_MODE_GRAY:
    case FT_PIXEL_MODE_LCD: bytes = b->width; break;
    case FT_PIXEL_MODE_BGRA: bytes = (size_t)b->width * 4; break;
    default: return 0;
    }
    if (b->rows && (b->pitch < 0 || (size_t)b->pitch < bytes || !b->buffer))
        return 0;
    for (unsigned r = 0; r < b->rows; r++) {
        const uint8_t *row = b->buffer + (size_t)r * (size_t)b->pitch;
        if (b->pixel_mode == FT_PIXEL_MODE_MONO && b->width % 8) {
            port_md5_update(m, row, bytes - 1);
            uint8_t last = row[bytes - 1] & (uint8_t)(0xFF << (8 - b->width % 8));
            port_md5_update(m, &last, 1);
        } else {
            port_md5_update(m, row, bytes);
        }
    }
    return 1;
}

enum effect { PLAIN, BOLD, OBLIQUE, STROKED };

/* What TEXT renders to on FACE: for each character its glyph index, the
 * load's result, the advance and the bitmap. */
static const FT_ULong text[] = {'H', 'a', 'm', 'b', 'u', 'r', 'g', 'e', 'f', 'o', 'n', 's', 't', 'i', 'v', ' ',
                                'A', 'V', 0xC5, 0xDF, 0x14A, 0x3A9, 0x416, 0x20AC, 0xFB01};
#define TEXT_LENGTH (sizeof text / sizeof text[0])

static int failures; /* loads, renders and bitmaps that failed, in all */

static void render_text(FT_Face face, int pixels, FT_Int32 load, FT_Render_Mode mode, enum effect effect,
                        const FT_Matrix *matrix, char hex[33]) {
    struct port_md5 m;
    port_md5_init(&m);
    if (FT_Set_Pixel_Sizes(face, 0, (FT_UInt)pixels))
        failures++;
    FT_Set_Transform(face, (FT_Matrix *)matrix, NULL);
    for (size_t i = 0; i < TEXT_LENGTH; i++) {
        FT_UInt index = FT_Get_Char_Index(face, text[i]);
        md5_int(&m, (long)index);
        FT_Error error = FT_Load_Glyph(face, index, load);
        md5_int(&m, error);
        if (error) {
            failures++;
            continue;
        }
        FT_GlyphSlot slot = face->glyph;
        md5_int(&m, slot->advance.x);
        md5_int(&m, slot->advance.y);
        if (effect == STROKED) {
            FT_Glyph glyph;
            FT_Stroker stroker;
            if (FT_Get_Glyph(slot, &glyph)) {
                failures++;
                continue;
            }
            if (FT_Stroker_New(lib, &stroker)) {
                FT_Done_Glyph(glyph);
                failures++;
                continue;
            }
            FT_Stroker_Set(stroker, 48, FT_STROKER_LINECAP_ROUND, FT_STROKER_LINEJOIN_ROUND, 0);
            if (FT_Glyph_Stroke(&glyph, stroker, 1) || FT_Glyph_To_Bitmap(&glyph, mode, NULL, 1)
                || !md5_bitmap(&m, &((FT_BitmapGlyph)glyph)->bitmap, ((FT_BitmapGlyph)glyph)->left,
                               ((FT_BitmapGlyph)glyph)->top))
                failures++;
            FT_Stroker_Done(stroker);
            FT_Done_Glyph(glyph);
            continue;
        }
        if (effect == BOLD)
            FT_Outline_EmboldenXY(&slot->outline, 64, 32);
        if (effect == OBLIQUE)
            FT_GlyphSlot_Oblique(slot);
        if (FT_Render_Glyph(slot, mode) || !md5_bitmap(&m, &slot->bitmap, slot->bitmap_left, slot->bitmap_top))
            failures++;
    }
    FT_Set_Transform(face, NULL, NULL);
    port_md5_hex(&m, hex);
}

/* The renders every TrueType face is put through. */
static const FT_Matrix rotate30 = {56756, -32768, 32768, 56756}; /* cos 30, sin 30 in 16.16 */
static const struct look {
    const char *name;
    int pixels;
    FT_Int32 load;
    FT_Render_Mode mode;
    enum effect effect;
    const FT_Matrix *matrix;
} looks[] = {
    {"hinted 13", 13, FT_LOAD_DEFAULT, FT_RENDER_MODE_NORMAL, PLAIN, NULL},
    {"unhinted 13", 13, FT_LOAD_NO_HINTING, FT_RENDER_MODE_NORMAL, PLAIN, NULL},
    {"auto-hinted 13", 13, FT_LOAD_FORCE_AUTOHINT, FT_RENDER_MODE_NORMAL, PLAIN, NULL},
    {"light 16", 16, FT_LOAD_TARGET_LIGHT, FT_RENDER_MODE_LIGHT, PLAIN, NULL},
    {"mono 12", 12, FT_LOAD_TARGET_MONO, FT_RENDER_MODE_MONO, PLAIN, NULL},
    {"lcd 12", 12, FT_LOAD_TARGET_LCD, FT_RENDER_MODE_LCD, PLAIN, NULL},
    {"unhinted 64", 64, FT_LOAD_NO_HINTING, FT_RENDER_MODE_NORMAL, PLAIN, NULL},
    {"unhinted 300", 300, FT_LOAD_NO_HINTING, FT_RENDER_MODE_NORMAL, PLAIN, NULL},
    {"rotated 20", 20, FT_LOAD_NO_HINTING, FT_RENDER_MODE_NORMAL, PLAIN, &rotate30},
    {"bold 18", 18, FT_LOAD_NO_HINTING, FT_RENDER_MODE_NORMAL, BOLD, NULL},
    {"oblique 18", 18, FT_LOAD_NO_HINTING, FT_RENDER_MODE_NORMAL, OBLIQUE, NULL},
    {"stroked 24", 24, FT_LOAD_NO_HINTING, FT_RENDER_MODE_NORMAL, STROKED, NULL},
};
#define LOOKS (sizeof looks / sizeof looks[0])

/* Every look of FACE, into DIGESTS. */
static void render_looks(FT_Face face, char digests[LOOKS][33]) {
    for (size_t i = 0; i < LOOKS; i++)
        render_text(face, looks[i].pixels, looks[i].load, looks[i].mode, looks[i].effect, looks[i].matrix,
                    digests[i]);
}

/* DIGESTS against WANT; each that differs is printed, to be read off. */
static int digests_are(const char *font, char digests[LOOKS][33], const char *const want[LOOKS]) {
    int same = 1;
    for (size_t i = 0; i < LOOKS; i++)
        if (strcmp(digests[i], want[i])) {
            printf("freetype-test: %s, %s: %s\n", font, looks[i].name, digests[i]);
            same = 0;
        }
    return same;
}

static int digests_equal(char a[LOOKS][33], char b[LOOKS][33]) {
    for (size_t i = 0; i < LOOKS; i++)
        if (strcmp(a[i], b[i]))
            return 0;
    return 1;
}

/* ---- the squares ------------------------------------------------- */

/* The square's outline in font units: one contour, its four corners in
 * the order drawn - clockwise in the TrueType fonts, counter-clockwise
 * in the CFF ones, as each format's outer contours go - RIGHT its right
 * side; advance 700. */
static int square_outline(FT_Face face, FT_UInt glyph, long right) {
    if (FT_Load_Glyph(face, glyph, FT_LOAD_NO_SCALE))
        return 0;
    const char *format = FT_Get_Font_Format(face);
    int truetype = format && !strcmp(format, "TrueType");
    if (!truetype && !(format && !strcmp(format, "CFF")))
        return 0;
    const FT_GlyphSlot slot = face->glyph;
    FT_Outline *o = &slot->outline;
    const long cw[4][2] = {{100, 100}, {100, 600}, {right, 600}, {right, 100}};
    const long ccw[4][2] = {{100, 100}, {right, 100}, {right, 600}, {100, 600}};
    const long(*want)[2] = truetype ? cw : ccw;
    if (slot->format != FT_GLYPH_FORMAT_OUTLINE || o->n_contours != 1 || o->n_points != 4 || o->contours[0] != 3
        || slot->metrics.horiAdvance != 700
        || FT_Outline_Get_Orientation(o) != (truetype ? FT_ORIENTATION_TRUETYPE : FT_ORIENTATION_POSTSCRIPT))
        return 0;
    for (int i = 0; i < 4; i++)
        if (o->points[i].x != want[i][0] || o->points[i].y != want[i][1] || !(o->tags[i] & FT_CURVE_TAG_ON))
            return 0;
    return 1;
}

/* What part of [a, a + 64) lies in [lo, hi), in 1/64 pixel. */
static long overlap(long a, long lo, long hi) {
    long from = a > lo ? a : lo, to = a + 64 < hi ? a + 64 : hi;
    return to > from ? to - from : 0;
}

static long floor64(long v) {
    return v >= 0 ? v / 64 : -((-v + 63) / 64);
}

/* The square rendered unhinted at PIXELS ppem, against the geometry: its
 * sides at 100 and 600 units (RIGHT on the right) are whole 1/64 pixels
 * at the sizes used, so the bitmap's place and size are exact, and each
 * pixel is the area it covers: exactly 255 when whole, 0 outside, and
 * within 1 of the area's share of 255 on an edge. */
static int square_pixels(FT_Face face, FT_UInt glyph, int pixels, long right) {
    long lo = 100 * pixels * 64, hi = right * pixels * 64, top = 600 * pixels * 64;
    if (lo % 1000 || hi % 1000 || top % 1000)
        return 0;
    lo /= 1000;
    hi /= 1000;
    top /= 1000;
    if (FT_Set_Pixel_Sizes(face, 0, (FT_UInt)pixels)
        || FT_Load_Glyph(face, glyph, FT_LOAD_NO_HINTING | FT_LOAD_NO_BITMAP)
        || FT_Render_Glyph(face->glyph, FT_RENDER_MODE_NORMAL))
        return 0;
    const FT_GlyphSlot slot = face->glyph;
    const FT_Bitmap *b = &slot->bitmap;
    long left = floor64(lo), right_px = floor64(hi + 63), bottom = floor64(lo), top_px = floor64(top + 63);
    if (b->pixel_mode != FT_PIXEL_MODE_GRAY || slot->bitmap_left != left || slot->bitmap_top != top_px
        || (long)b->width != right_px - left || (long)b->rows != top_px - bottom || b->pitch < (int)b->width)
        return 0;
    for (long r = 0; r < (long)b->rows; r++)
        for (long c = 0; c < (long)b->width; c++) {
            long ox = overlap((left + c) * 64, lo, hi), oy = overlap((top_px - 1 - r) * 64, lo, top);
            int value = b->buffer[r * b->pitch + c];
            long scaled = ox * oy * 255; /* the area's share of 255, times 4096 */
            if (ox == 64 && oy == 64 ? value != 255
                : ox == 0 || oy == 0 ? value != 0
                : value * 4096L < scaled - 4096 || value * 4096L > scaled + 4096)
                return 0;
        }
    return 1;
}

static const int square_sizes[] = {10, 15, 25, 40};

static int square_renders(FT_Face face, FT_UInt glyph, long right) {
    for (size_t i = 0; i < sizeof square_sizes / sizeof square_sizes[0]; i++)
        if (!square_pixels(face, glyph, square_sizes[i], right))
            return 0;
    return 1;
}

static int design_is(FT_Face face, FT_Fixed want) {
    FT_Fixed got = 0;
    return !FT_Get_Var_Design_Coordinates(face, 1, &got) && got == want;
}

static void variable_square(FT_Face face) {
    FT_UInt g = FT_Get_Char_Index(face, '!');
    check(FT_HAS_MULTIPLE_MASTERS(face));
    FT_MM_Var *mm = NULL;
    check(!FT_Get_MM_Var(face, &mm));
    if (mm) {
        /* FreeType counts the default instance as a named one. */
        check(mm->num_axis == 1 && mm->num_namedstyles == 1 && mm->axis[0].tag == TAG('w', 'g', 'h', 't')
              && mm->axis[0].minimum == 100 << 16 && mm->axis[0].def == 400 << 16
              && mm->axis[0].maximum == 900 << 16);
        FT_Done_MM_Var(lib, mm);
    }
    check(square_outline(face, g, 600) && square_renders(face, g, 600));
    FT_Fixed c = 900 << 16;
    check(!FT_Set_Var_Design_Coordinates(face, 1, &c));
    check(design_is(face, 900 << 16));
    check(square_outline(face, g, 700) && square_renders(face, g, 700));
    c = 650 << 16;
    check(!FT_Set_Var_Design_Coordinates(face, 1, &c));
    check(square_outline(face, g, 650) && square_renders(face, g, 650));
    /* The same place as a normalised coordinate: (650 - 400) / 500. */
    FT_Fixed half = 1 << 15;
    check(!FT_Set_Var_Blend_Coordinates(face, 1, &half));
    check(design_is(face, 650 << 16));
    check(square_outline(face, g, 650));
    /* Past the axis, the coordinate is clamped to its end. */
    c = 2000 << 16;
    check(!FT_Set_Var_Design_Coordinates(face, 1, &c));
    check(square_outline(face, g, 700));
    /* Below the default the one tuple (its peak at +1) does not apply. */
    c = 250 << 16;
    check(!FT_Set_Var_Design_Coordinates(face, 1, &c));
    check(square_outline(face, g, 600));
    check(!FT_Set_Var_Design_Coordinates(face, 0, NULL));
    check(design_is(face, 400 << 16));
    check(square_outline(face, g, 600));
}

/* The colour glyph: premultiplied BGRA, the PNG's own pixels. */
static int colour_pixels(const FT_Bitmap *b) {
    if (b->pixel_mode != FT_PIXEL_MODE_BGRA || b->width != COLOUR_W || b->rows != COLOUR_H
        || b->pitch < COLOUR_W * 4)
        return 0;
    for (int y = 0; y < COLOUR_H; y++)
        for (int x = 0; x < COLOUR_W; x++) {
            const uint8_t *in = &colour_rgba[y][x * 4], *got = &b->buffer[y * b->pitch + x * 4];
            unsigned a = in[3];
            /* round(c * a / 255): 255 is odd, so never a half */
            uint8_t want[4] = {(uint8_t)((2 * in[2] * a + 255) / 510), (uint8_t)((2 * in[1] * a + 255) / 510),
                               (uint8_t)((2 * in[0] * a + 255) / 510), (uint8_t)a};
            if (memcmp(got, want, 4))
                return 0;
        }
    return 1;
}

/* FreeType takes a font with an sbix table as bitmap-only (not scalable),
 * and places the bitmap from the glyph's outline box: its origin (1, 2)
 * moved by the square's left side bearing and bottom, 100 units, 2 pixels
 * at 20 ppem. */
static void colour_glyph(FT_Face face) {
    check(FT_HAS_COLOR(face) && FT_HAS_SBIX(face) && !FT_IS_SCALABLE(face) && FT_HAS_FIXED_SIZES(face)
          && face->num_fixed_sizes == 1 && face->available_sizes[0].y_ppem == 20 * 64);
    check(!FT_Select_Size(face, 0));
    check(!FT_Load_Glyph(face, 1, FT_LOAD_COLOR));
    const FT_GlyphSlot slot = face->glyph;
    check(slot->format == FT_GLYPH_FORMAT_BITMAP && colour_pixels(&slot->bitmap));
    check(slot->bitmap_left == 1 + 2 && slot->bitmap_top == 2 + COLOUR_H + 2);
    check(slot->advance.x == 14 * 64); /* 700 units */
    /* Without FT_LOAD_COLOR, grey: opaque white none, opaque black all,
     * transparent none. */
    check(!FT_Load_Glyph(face, 1, FT_LOAD_DEFAULT));
    const FT_Bitmap *b = &slot->bitmap;
    check(b->pixel_mode == FT_PIXEL_MODE_GRAY && b->width == COLOUR_W && b->rows == COLOUR_H
          && b->pitch >= COLOUR_W && b->buffer[3] == 0 && b->buffer[2 * b->pitch] == 255
          && b->buffer[b->pitch + 2] == 0);
}

/* COLR version 0: the layer and palette as written; rendered with
 * FT_LOAD_COLOR, the square in palette entry 1, every whole pixel that
 * colour (BGRA, opaque) and none outside. */
static void colour_layers(FT_Face face) {
    check(FT_HAS_COLOR(face) && FT_IS_SCALABLE(face));
    FT_UInt layer_glyph = 0, layer_colour = 0;
    FT_LayerIterator iterator;
    iterator.p = NULL;
    check(FT_Get_Color_Glyph_Layer(face, 1, &layer_glyph, &layer_colour, &iterator) && layer_glyph == 1
          && layer_colour == 1 && iterator.num_layers == 1);
    check(!FT_Get_Color_Glyph_Layer(face, 1, &layer_glyph, &layer_colour, &iterator));
    iterator.p = NULL;
    check(!FT_Get_Color_Glyph_Layer(face, 0, &layer_glyph, &layer_colour, &iterator));
    FT_Palette_Data palettes;
    FT_Color *palette = NULL;
    check(!FT_Palette_Data_Get(face, &palettes) && palettes.num_palettes == 1 && palettes.num_palette_entries == 2);
    check(!FT_Palette_Select(face, 0, &palette) && palette && palette[1].blue == 200 && palette[1].green == 100
          && palette[1].red == 50 && palette[1].alpha == 255 && palette[0].red == 255 && palette[0].blue == 0);
    check(!FT_Set_Pixel_Sizes(face, 0, 10) && !FT_Load_Glyph(face, 1, FT_LOAD_COLOR | FT_LOAD_NO_HINTING)
          && !FT_Render_Glyph(face->glyph, FT_RENDER_MODE_NORMAL));
    const FT_Bitmap *b = &face->glyph->bitmap;
    int painted = b->pixel_mode == FT_PIXEL_MODE_BGRA && face->glyph->bitmap_left == 1
                  && face->glyph->bitmap_top == 6 && b->width == 5 && b->rows == 5 && b->pitch >= 20;
    for (unsigned y = 0; painted && y < 5; y++)
        for (unsigned x = 0; x < 5; x++) {
            const uint8_t *px = &b->buffer[y * (unsigned)b->pitch + 4 * x];
            if (px[0] != 200 || px[1] != 100 || px[2] != 50 || px[3] != 255)
                painted = 0;
        }
    check(painted);
}

/* A collection (ttcf 1.0) of FONTS, each written again with offsets from
 * the collection's start. Each head keeps its font's own checksum
 * adjustment, which its directory checksum then includes (the
 * specification takes it as 0 there); FreeType reads neither. */
static int make_collection(struct out *o, const struct out *fonts, int count) {
    put32(o, TAG('t', 't', 'c', 'f'));
    put32(o, 0x00010000);
    put32(o, (uint32_t)count);
    for (int i = 0; i < count; i++)
        put32(o, 0);
    for (int i = 0; i < count; i++) {
        struct table t[MAX_TABLES];
        int n = sfnt_tables(fonts[i].data, fonts[i].size, t);
        if (n < 0)
            return 0;
        pad4(o);
        set32(o, 12 + 4 * (size_t)i, (uint32_t)o->size);
        sfnt_write(o, get32(fonts[i].data), t, n);
    }
    return !o->failed;
}

static void collection(const struct out *tt, const struct out *otf) {
    struct out fonts[2] = {*tt, *otf}, ttc = {0};
    check(make_collection(&ttc, fonts, 2));
    FT_Face face = NULL;
    FT_Error opened = FT_New_Memory_Face(lib, ttc.data, (FT_Long)ttc.size, -1, &face);
    check(!opened && face->num_faces == 2);
    if (!opened)
        FT_Done_Face(face);
    static const char *const formats[2] = {"TrueType", "CFF"};
    for (int i = 0; i < 2; i++) {
        FT_Error error = FT_New_Memory_Face(lib, ttc.data, (FT_Long)ttc.size, i, &face);
        check(!error);
        if (error)
            continue;
        const char *format = FT_Get_Font_Format(face);
        check(face->num_faces == 2 && face->face_index == i && format && !strcmp(format, formats[i])
              && face->family_name && !strcmp(face->family_name, "Taaj Square"));
        check(square_outline(face, 1, 600) && square_renders(face, 1, 600));
        FT_Done_Face(face);
    }
    opened = FT_New_Memory_Face(lib, ttc.data, (FT_Long)ttc.size, 2, &face);
    check(opened == FT_Err_Invalid_Argument);
    if (!opened)
        FT_Done_Face(face);
    free(ttc.data);
}

static void made_fonts(void) {
    struct out tt = {0}, var = {0}, otf = {0}, png = {0}, sbix = {0}, bitmap = {0}, layered = {0};
    make_truetype(&tt, 0, NULL, 0);
    make_truetype(&var, 1, NULL, 0);
    make_opentype(&otf);
    check(make_png(&png));
    sbix_table(&sbix, &png);
    make_truetype(&bitmap, 0, &sbix, 0);
    make_truetype(&layered, 0, NULL, 1);
    check(!tt.failed && !var.failed && !otf.failed && !sbix.failed && !bitmap.failed && !layered.failed);
    /* Each whole font's checksum is the one head's adjustment makes. */
    check(checksum(tt.data, tt.size) == 0xB1B0AFBA && checksum(otf.data, otf.size) == 0xB1B0AFBA);

    const struct {
        const uint8_t *data;
        size_t size;
    } squares[] = {{tt.data, tt.size}, {cff_square, sizeof cff_square}, {otf.data, otf.size}};
    for (size_t i = 0; i < sizeof squares / sizeof squares[0]; i++) {
        FT_Face face;
        FT_Error error = FT_New_Memory_Face(lib, squares[i].data, (FT_Long)squares[i].size, 0, &face);
        check(!error);
        if (error)
            continue;
        FT_UInt g = FT_Get_Char_Index(face, '!');
        check(g == 1 && face->num_glyphs == 2 && face->units_per_EM == 1000 && FT_IS_SCALABLE(face));
        check(face->family_name && !strcmp(face->family_name, i == 1 ? "TaajSquare" : "Taaj Square"));
        check(square_outline(face, g, 600));
        check(square_renders(face, g, 600));
        FT_Done_Face(face);
    }
    FT_Face face;
    FT_Error error = FT_New_Memory_Face(lib, var.data, (FT_Long)var.size, 0, &face);
    check(!error);
    if (!error) {
        variable_square(face);
        FT_Done_Face(face);
    }
    error = FT_New_Memory_Face(lib, bitmap.data, (FT_Long)bitmap.size, 0, &face);
    check(!error);
    if (!error) {
        colour_glyph(face);
        FT_Done_Face(face);
    }
    error = FT_New_Memory_Face(lib, layered.data, (FT_Long)layered.size, 0, &face);
    check(!error);
    if (!error) {
        colour_layers(face);
        FT_Done_Face(face);
    }
    collection(&tt, &otf);
    free(tt.data);
    free(var.data);
    free(otf.data);
    free(png.data);
    free(sbix.data);
    free(bitmap.data);
    free(layered.data);
}

/* ---- WOFF and WOFF2 written here ------------------------------------ */

static size_t sfnt_size(const struct table *t, int n) {
    size_t total = 12 + 16 * (size_t)n;
    for (int i = 0; i < n; i++)
        total += (t[i].length + 3) & ~(size_t)3;
    return total;
}

/* WOFF 1.0: each table compressed by zlib, or stored when that is no
 * smaller. */
static int write_woff(const uint8_t *ttf, size_t size, struct out *o) {
    struct table t[MAX_TABLES];
    int n = sfnt_tables(ttf, size, t);
    if (n < 0)
        return 0;
    qsort(t, (size_t)n, sizeof *t, by_tag);
    put32(o, TAG('w', 'O', 'F', 'F'));
    put32(o, get32(ttf));
    put32(o, 0);             /* length, set below */
    put16(o, (unsigned)n);
    put16(o, 0);
    put32(o, (uint32_t)sfnt_size(t, n));
    put16(o, 1);
    put16(o, 0);
    for (int i = 0; i < 5; i++)
        put32(o, 0);         /* no metadata, no private data */
    size_t directory = o->size;
    for (int i = 0; i < n * 5; i++)
        put32(o, 0);
    for (int i = 0; i < n; i++) {
        uLongf packed = compressBound(t[i].length);
        uint8_t *buffer = malloc(packed);
        if (!buffer || compress2(buffer, &packed, t[i].data, t[i].length, 9) != Z_OK) {
            free(buffer);
            return 0;
        }
        size_t offset = o->size;
        if (packed < t[i].length) {
            put(o, buffer, packed);
        } else {
            packed = t[i].length;
            put(o, t[i].data, t[i].length);
        }
        free(buffer);
        pad4(o);
        size_t e = directory + 20 * (size_t)i;
        set32(o, e, t[i].tag);
        set32(o, e + 4, (uint32_t)offset);
        set32(o, e + 8, (uint32_t)packed);
        set32(o, e + 12, (uint32_t)t[i].length);
        set32(o, e + 16, t[i].checksum);
    }
    set32(o, 8, (uint32_t)o->size);
    return !o->failed;
}

static void put_base128(struct out *o, uint32_t v) {
    uint8_t b[5];
    int n = 0;
    do {
        b[n++] = v & 0x7F;
        v >>= 7;
    } while (v);
    while (n--)
        put8(o, b[n] | (n ? 0x80 : 0));
}

/* WOFF2's known table tags (its section 4.1), by flag index. */
static const char woff2_known[63][5] = {
    "cmap", "head", "hhea", "hmtx", "maxp", "name", "OS/2", "post", "cvt ", "fpgm", "glyf", "loca", "prep",
    "CFF ", "VORG", "EBDT", "EBLC", "gasp", "hdmx", "kern", "LTSH", "PCLT", "VDMX", "vhea", "vmtx", "BASE",
    "GDEF", "GPOS", "GSUB", "EBSC", "JSTF", "MATH", "CBDT", "CBLC", "COLR", "CPAL", "SVG ", "sbix", "acnt",
    "avar", "bdat", "bloc", "bsln", "cvar", "fdsc", "feat", "fmtx", "fvar", "gvar", "hsty", "just", "lcar",
    "mort", "morx", "opbd", "prop", "trak", "Zapf", "Silf", "Glat", "Gloc", "Feat", "Sill",
};

/* WOFF2: every table with its null transform (glyf and loca as version
 * 3, the rest as version 0), all in one Brotli stream; a known tag by its
 * index, as an encoder must give it. The stream is padded to 4 bytes, as
 * FreeType's reader (like the reference decoder) requires even with
 * nothing after it. */
static int write_woff2(const uint8_t *ttf, size_t size, struct out *o) {
    struct table t[MAX_TABLES];
    int n = sfnt_tables(ttf, size, t);
    if (n < 0)
        return 0;
    qsort(t, (size_t)n, sizeof *t, by_tag);
    struct out raw = {0};
    for (int i = 0; i < n; i++)
        put(&raw, t[i].data, t[i].length);
    size_t packed = BrotliEncoderMaxCompressedSize(raw.size);
    uint8_t *buffer = packed ? malloc(packed) : NULL;
    if (raw.failed || !buffer
        || !BrotliEncoderCompress(11, 22, BROTLI_MODE_FONT, raw.size, raw.data, &packed, buffer)) {
        free(raw.data);
        free(buffer);
        return 0;
    }
    free(raw.data);
    put32(o, TAG('w', 'O', 'F', '2'));
    put32(o, get32(ttf));
    put32(o, 0);             /* length, set below */
    put16(o, (unsigned)n);
    put16(o, 0);
    put32(o, (uint32_t)sfnt_size(t, n));
    put32(o, (uint32_t)packed);
    put16(o, 1);
    put16(o, 0);
    for (int i = 0; i < 5; i++)
        put32(o, 0);
    for (int i = 0; i < n; i++) {
        int null3 = t[i].tag == TAG('g', 'l', 'y', 'f') || t[i].tag == TAG('l', 'o', 'c', 'a');
        unsigned index = 63;
        for (unsigned k = 0; k < 63; k++)
            if (get32((const uint8_t *)woff2_known[k]) == t[i].tag)
                index = k;
        put8(o, index | (null3 ? 3 << 6 : 0));
        if (index == 63)
            put32(o, t[i].tag);
        put_base128(o, (uint32_t)t[i].length);
    }
    put(o, buffer, packed);
    free(buffer);
    pad4(o);
    set32(o, 8, (uint32_t)o->size);
    return !o->failed;
}

/* ---- DejaVu Sans, and Red Hat Text ----------------------------------- */

/* A's tables, as FT_Load_Sfnt_Table gives them (HarfBuzz reads GSUB,
 * GPOS and cmap so, through Skia), byte for byte B's, but for the tags in
 * SKIP (0 or a list ending in 0); A and B have as many tables. In head,
 * the checksum adjustment and flag 11 (converted) are not compared: a
 * WOFF2 decoder sets them anew. Each table that differs is printed. */
static int tables_match(FT_Face a, FT_Face b, const char *what, const uint32_t *skip) {
    FT_ULong count_a = 0, count_b = 0, tag, length;
    if (FT_Sfnt_Table_Info(a, 0, NULL, &count_a) || FT_Sfnt_Table_Info(b, 0, NULL, &count_b) || count_a != count_b
        || count_a == 0)
        return 0;
    int same = 1;
    for (FT_UInt i = 0; i < count_a; i++) {
        if (FT_Sfnt_Table_Info(a, i, &tag, &length)) {
            same = 0;
            continue;
        }
        int skipped = 0;
        for (const uint32_t *k = skip; k && *k; k++)
            skipped |= *k == tag;
        if (skipped)
            continue;
        FT_ULong length_b = 0;
        uint8_t *x = malloc(length ? length : 1), *y = NULL;
        int equal = x && !FT_Load_Sfnt_Table(a, tag, 0, x, &length) && !FT_Load_Sfnt_Table(b, tag, 0, NULL, &length_b)
                    && length_b == length && (y = malloc(length ? length : 1)) != NULL
                    && !FT_Load_Sfnt_Table(b, tag, 0, y, &length_b);
        if (equal && tag == TAG('h', 'e', 'a', 'd') && length >= 54) {
            memset(x + 8, 0, 4);
            memset(y + 8, 0, 4);
            x[16] &= (uint8_t)~0x08;
            y[16] &= (uint8_t)~0x08;
        }
        equal = equal && !memcmp(x, y, length);
        if (!equal) {
            printf("freetype-test: %s: table %c%c%c%c differs\n", what, (char)(tag >> 24), (char)(tag >> 16),
                   (char)(tag >> 8), (char)tag);
            same = 0;
        }
        free(x);
        free(y);
    }
    return same;
}

/* The looks' MD5 sums, worked out on the host from the same release with
 * the same modules and options (FreeType's arithmetic is integer: they
 * hold on every machine). */
static const char *const dejavu_want[LOOKS] = {
    "2cea446afd08857184e0725c5f884b06", /* hinted 13 */
    "989d72d39fe173478d77e80d694438c9", /* unhinted 13 */
    "466f3ff32938f6af7cd7da0ee15b7322", /* auto-hinted 13 */
    "9a77ae8127c8a27b60fa019ab59405a9", /* light 16 */
    "e0366468de3d3e53c86a9688a2ae1f6a", /* mono 12 */
    "784b2235b913c8b9bcdc1575a845496d", /* lcd 12 */
    "ba8189d512e0b37591b7daa77780aff0", /* unhinted 64 */
    "e913c08631bc9549db7e16a3a708709e", /* unhinted 300 */
    "0e9b5f35f57f23359f800f2414e0a8a5", /* rotated 20 */
    "cbe29a056885f60400d3596df73cc318", /* bold 18 */
    "0576579e1a600a2bb0a72afdb75ffbdd", /* oblique 18 */
    "ca69393966b4ff71d9bcdc3b63b7e807", /* stroked 24 */
};
static const char *const redhat_want[LOOKS] = {
    "43ad914d2725cfb57564a684cdc120c6", /* hinted 13 */
    "c55e7c52570cd8e577faa2d8932bda90", /* unhinted 13 */
    "14d78be32d7a31833b090d64d3201a41", /* auto-hinted 13 */
    "eaaea32c7c518b2a2e4d0abc457c1392", /* light 16 */
    "fe8f645e392d672a17342579d30d4947", /* mono 12 */
    "8ec416faac38078d2b04fdba15b713d7", /* lcd 12 */
    "42920713ac8d488a16e9d92315e16c1b", /* unhinted 64 */
    "504bfe52d277e6f0ca72207b3a1850fe", /* unhinted 300 */
    "9ab60e5ea2cba967fe7b81c4ffde4ff0", /* rotated 20 */
    "1618e4858b0962b5215fa4d88111bd97", /* bold 18 */
    "2d8936d21e34a6f20c68e7b4958ca7fd", /* oblique 18 */
    "43e36207fd1740bf810feedc1a516567", /* stroked 24 */
};

static void dejavu(const uint8_t *ttf, size_t size) {
    FT_Face face;
    FT_Error error = FT_New_Face(lib, "DejaVuSans.ttf", 0, &face);
    check(!error);
    if (error)
        return;
    check(face->num_faces == 1 && face->family_name && !strcmp(face->family_name, "DejaVu Sans")
          && face->style_name && !strcmp(face->style_name, "Book"));
    check(face->units_per_EM == 2048 && face->num_glyphs == 6253);
    check(face->ascender == 1901 && face->descender == -483 && face->height == 2384);
    check(FT_IS_SCALABLE(face) && FT_IS_SFNT(face) && FT_HAS_HORIZONTAL(face) && FT_HAS_KERNING(face)
          && !FT_HAS_MULTIPLE_MASTERS(face) && !FT_HAS_COLOR(face) && !FT_HAS_FIXED_SIZES(face));
    check(face->charmap && face->charmap->encoding == FT_ENCODING_UNICODE);
    const char *ps = FT_Get_Postscript_Name(face);
    check(ps && !strcmp(ps, "DejaVuSans"));
    const TT_OS2 *os2 = FT_Get_Sfnt_Table(face, FT_SFNT_OS2);
    check(os2 && os2->usWeightClass == 400);
    FT_UInt a = FT_Get_Char_Index(face, 'A'), v = FT_Get_Char_Index(face, 'V');
    check(a == 36 && v == 57);
    char name[32];
    check(!FT_Get_Glyph_Name(face, a, name, sizeof name) && !strcmp(name, "A"));
    check(FT_Get_Name_Index(face, "A") == a);
    FT_Vector kern = {0, 0};
    check(!FT_Get_Kerning(face, a, v, FT_KERNING_UNSCALED, &kern) && kern.x == -131 && kern.y == 0);
    FT_Fixed advance = 0;
    check(!FT_Get_Advance(face, a, FT_LOAD_NO_SCALE, &advance) && advance == 1401);
    check(FT_Get_Char_Index(face, 0x10FFFD) == 0);
    /* Every character the map gives. */
    FT_UInt index;
    long mapped = 0;
    for (FT_ULong c = FT_Get_First_Char(face, &index); index; c = FT_Get_Next_Char(face, c, &index))
        mapped++;
    check(mapped == 5918);

    char by_path[LOOKS][33], by_memory[LOOKS][33];
    int failed = failures;
    render_looks(face, by_path);
    check(failures == failed);
    check(digests_are("DejaVuSans.ttf", by_path, dejavu_want));
    FT_Done_Face(face);

    /* From memory, as WebKit opens a web font: the same. */
    error = FT_New_Memory_Face(lib, ttf, (FT_Long)size, 0, &face);
    check(!error);
    if (!error) {
        render_looks(face, by_memory);
        check(digests_equal(by_path, by_memory));
        FT_Done_Face(face);
    }

    /* As WOFF and as WOFF2: the same tables, the same glyphs, the same
     * pixels. */
    struct out woff = {0}, woff2 = {0};
    check(write_woff(ttf, size, &woff));
    check(write_woff2(ttf, size, &woff2));
    FT_Face plain;
    error = FT_New_Memory_Face(lib, ttf, (FT_Long)size, 0, &plain);
    check(!error);
    const struct out *packed[2] = {&woff, &woff2};
    for (int i = 0; i < 2 && !error; i++) {
        FT_Error e = FT_New_Memory_Face(lib, packed[i]->data, (FT_Long)packed[i]->size, 0, &face);
        check(!e);
        if (e)
            continue;
        char digests[LOOKS][33];
        check(face->num_glyphs == 6253 && face->family_name && !strcmp(face->family_name, "DejaVu Sans"));
        check(tables_match(plain, face, i ? "DejaVu Sans as WOFF2" : "DejaVu Sans as WOFF", NULL));
        render_looks(face, digests);
        check(digests_equal(by_path, digests));
        FT_Done_Face(face);
    }
    if (!error)
        FT_Done_Face(plain);
    /* WOFF2 is smaller than WOFF, which is smaller than the TTF. */
    check(woff2.size < woff.size && woff.size < size);
    free(woff.data);
    free(woff2.data);
}

/* FoxitSerif.pfb: despite its name, a bare CFF font (pdf.js's copy of
 * Chromium's ChromSerifOTF). */
static const char *const foxit_want[LOOKS] = {
    "ea631bb49b078746d14b45f815855616", /* hinted 13 */
    "d118f0d88d58122d2c174a96268ef4bb", /* unhinted 13 */
    "f14a72e752a54533c23e4d694983ee96", /* auto-hinted 13 */
    "97734f22b245ffeaec81f5c2d9b60d28", /* light 16 */
    "5a85e8cb838eddb879cafffbf9a9b7d3", /* mono 12 */
    "5d66654a102e67dfb3424ba9c0d9256f", /* lcd 12 */
    "cec4153988cc5a902e2f47961a570963", /* unhinted 64 */
    "0dbb85e3aeded0ce3c45d8869e310008", /* unhinted 300 */
    "8b2afd4c6c6bdf0b42237ca6392b6674", /* rotated 20 */
    "e18385ec506acdb0ff73640c13f54e45", /* bold 18 */
    "0f1e90b36f90728b5edad8670e28cafe", /* oblique 18 */
    "69c4f725298151d42abdcc46a90464f0", /* stroked 24 */
};

static void cff_font(const uint8_t *cff, size_t size) {
    FT_Face face;
    FT_Error error = FT_New_Face(lib, "FoxitSerif.pfb", 0, &face);
    check(!error);
    if (error)
        return;
    check(face->family_name && !strcmp(face->family_name, "Chrom Serif OTF") && face->style_name
          && !strcmp(face->style_name, "Regular") && face->num_glyphs == 230);
    check(FT_IS_SCALABLE(face) && !FT_IS_SFNT(face) && face->units_per_EM == 1000);
    const char *ps = FT_Get_Postscript_Name(face);
    check(ps && !strcmp(ps, "ChromSerifOTF"));
    char by_path[LOOKS][33], by_memory[LOOKS][33];
    int failed = failures;
    render_looks(face, by_path);
    check(failures == failed);
    check(digests_are("FoxitSerif.pfb", by_path, foxit_want));
    FT_Done_Face(face);
    error = FT_New_Memory_Face(lib, cff, (FT_Long)size, 0, &face);
    check(!error);
    if (!error) {
        render_looks(face, by_memory);
        check(digests_equal(by_path, by_memory));
        FT_Done_Face(face);
    }
}

static void redhat(const uint8_t *woff, size_t woff_size, const uint8_t *woff2, size_t woff2_size) {
    FT_Face face1, face2;
    FT_Error e1 = FT_New_Memory_Face(lib, woff, (FT_Long)woff_size, 0, &face1);
    FT_Error e2 = FT_New_Memory_Face(lib, woff2, (FT_Long)woff2_size, 0, &face2);
    check(!e1 && !e2);
    if (!e1 && !e2) {
        check(face1->family_name && !strcmp(face1->family_name, "Red Hat Text") && face2->family_name
              && !strcmp(face2->family_name, "Red Hat Text"));
        check(face1->num_glyphs == 423 && face2->num_glyphs == 423);
        char d1[LOOKS][33], d2[LOOKS][33];
        int failed = failures;
        render_looks(face1, d1);
        render_looks(face2, d2);
        check(failures == failed);
        check(digests_are("RedHatText-Regular.woff", d1, redhat_want));
        check(digests_equal(d1, d2));
        /* Only glyf and loca were transformed. */
        static const uint32_t transformed[] = {TAG('g', 'l', 'y', 'f'), TAG('l', 'o', 'c', 'a'), 0};
        check(tables_match(face1, face2, "Red Hat Text", transformed));
    }
    if (!e1)
        FT_Done_Face(face1);
    if (!e2)
        FT_Done_Face(face2);
}

/* ---- hostile fonts ----------------------------------------------- */

/* DATA opened as a font: if it opens, TEXT is loaded and rendered (in
 * colour where it has colour); 1 if it opened. */
static int try_font(const uint8_t *data, size_t size) {
    FT_Face face;
    if (FT_New_Memory_Face(lib, data, (FT_Long)size, 0, &face))
        return 0;
    if (!FT_Set_Pixel_Sizes(face, 0, 16))
        for (size_t i = 0; i < TEXT_LENGTH; i++)
            if (!FT_Load_Glyph(face, FT_Get_Char_Index(face, text[i]), FT_LOAD_DEFAULT | FT_LOAD_COLOR))
                FT_Render_Glyph(face->glyph, FT_RENDER_MODE_NORMAL);
    FT_Done_Face(face);
    return 1;
}

/* Each of the first 64 bytes of DATA changed in turn, then 192 more
 * spread over the rest; how many changed files opened. */
static int changed(const uint8_t *data, size_t size) {
    uint8_t *copy = malloc(size);
    if (!copy || size < 256) {
        free(copy);
        return -1;
    }
    memcpy(copy, data, size);
    int opened = 0;
    for (size_t j = 0; j < 64 + 192; j++) {
        size_t at = j < 64 ? j : 64 + (size - 64) * (j - 64) / 192;
        copy[at] ^= 0xA5;
        opened += try_font(copy, size);
        copy[at] = data[at];
    }
    free(copy);
    return opened;
}

/* A WOFF2 file's table directory end and Brotli stream's size, or 0. */
static size_t woff2_stream(const uint8_t *data, size_t size, size_t *stream_size) {
    if (size < 48 || get32(data) != TAG('w', 'O', 'F', '2'))
        return 0;
    size_t at = 48;
    for (unsigned i = 0, n = get16(data + 12); i < n; i++) {
        if (at >= size)
            return 0;
        unsigned flags = data[at++];
        uint32_t tag = 0;
        if ((flags & 63) == 63) {
            if (at + 4 > size)
                return 0;
            tag = get32(data + at);
            at += 4;
        } else if ((flags & 63) == 10) {
            tag = TAG('g', 'l', 'y', 'f');
        } else if ((flags & 63) == 11) {
            tag = TAG('l', 'o', 'c', 'a');
        }
        unsigned version = flags >> 6;
        int lengths = 1 + ((tag == TAG('g', 'l', 'y', 'f') || tag == TAG('l', 'o', 'c', 'a')) ? version == 0 : version != 0);
        while (lengths--) {
            int more = 1;
            for (int k = 0; more; k++) {
                if (at >= size || k == 5)
                    return 0;
                more = data[at++] & 0x80;
            }
        }
    }
    *stream_size = get32(data + 20);
    return at + *stream_size <= size ? at : 0;
}

/* A WOFF2 file's tables (glyf and loca transformed) changed after
 * decompression and compressed again (without its metadata): each of
 * COUNT bytes spread over the stream in turn. How many changed files
 * opened, or -1. */
static int changed_inside(const uint8_t *data, size_t size, int count) {
    size_t packed, start = woff2_stream(data, size, &packed);
    size_t room = 1 << 20, plain_size = room;
    uint8_t *plain = malloc(room), *copy = malloc(start + BrotliEncoderMaxCompressedSize(room) + 4);
    if (!start || !plain || !copy
        || BrotliDecoderDecompress(packed, data + start, &plain_size, plain) != BROTLI_DECODER_RESULT_SUCCESS) {
        free(plain);
        free(copy);
        return -1;
    }
    int opened = 0;
    /* First unchanged: compressed again, it must still open. */
    for (int j = -1; j < count; j++) {
        size_t at = j < 0 ? 0 : plain_size * (size_t)j / (size_t)count;
        uint8_t change = j < 0 ? 0 : 0x5A;
        plain[at] ^= change;
        size_t out = BrotliEncoderMaxCompressedSize(plain_size);
        memcpy(copy, data, start);
        memset(copy + 28, 0, 20); /* no metadata or private data: dropped */
        if (!BrotliEncoderCompress(1, 22, BROTLI_MODE_FONT, plain_size, plain, &out, copy + start)) {
            opened = -1;
            break;
        }
        size_t total = (start + out + 3) & ~(size_t)3;
        memset(copy + start + out, 0, total - start - out);
        uint8_t field[4] = {(uint8_t)(out >> 24), (uint8_t)(out >> 16), (uint8_t)(out >> 8), (uint8_t)out};
        memcpy(copy + 20, field, 4);
        uint8_t length[4] = {(uint8_t)(total >> 24), (uint8_t)(total >> 16), (uint8_t)(total >> 8), (uint8_t)total};
        memcpy(copy + 8, length, 4);
        int opens = try_font(copy, total);
        plain[at] ^= change;
        if (j < 0 && !opens) {
            opened = -1;
            break;
        }
        if (j >= 0)
            opened += opens;
    }
    free(plain);
    free(copy);
    return opened;
}

static void hostile(const uint8_t *ttf, size_t ttf_size, const uint8_t *woff, size_t woff_size, const uint8_t *woff2,
                    size_t woff2_size, const uint8_t *cff, size_t cff_size) {
    /* Formats whose drivers are left out: no driver takes them. A FreeType
     * with all its drivers gives other errors for these three (checked
     * with the host's own FreeType, 2.13: 3, 3 and 185), so each refusal is the driver's absence;
     * the module check (library()) covers the rest. */
#define FORMAT(bytes) {bytes, sizeof bytes - 1}
    static const struct {
        const char *bytes;
        size_t size;
    } others[] = {
        FORMAT("%!PS-AdobeFont-1.0: Taaj 001.000\n/FontType 1 def\ncurrentfile eexec\n"), /* Type 1 */
        FORMAT("%!PS-TrueTypeFont-65536-65536-1\n/FontType 42 def\n"),                      /* Type 42 */
        FORMAT("STARTFONT 2.1\nFONT -taaj-\nSIZE 10 75 75\nFONTBOUNDINGBOX 8 8 0 0\n"),  /* BDF */
    };
    FT_Face face;
    int refused = 1;
    for (size_t i = 0; i < sizeof others / sizeof others[0]; i++) {
        uint8_t font[512];
        memset(font, 0, sizeof font);
        memcpy(font, others[i].bytes, others[i].size);
        FT_Error error = FT_New_Memory_Face(lib, font, sizeof font, 0, &face);
        if (error != FT_Err_Unknown_File_Format) {
            printf("freetype-test: format %zu was not refused\n", i);
            refused = 0;
        }
        if (!error)
            FT_Done_Face(face);
    }
    check(refused);
    check(FT_New_Face(lib, "no-such-font.ttf", 0, &face) == FT_Err_Cannot_Open_Resource);
    check(FT_New_Memory_Face(lib, ttf, 0, 0, &face) != 0);

    /* The TTF cut at 63 lengths. */
    int opened = 0;
    for (size_t k = 1; k < 64; k++)
        opened += try_font(ttf, ttf_size * k / 64);
    printf("freetype-test: cut TTFs opened: %d\n", opened);
    check(opened == 6);

    int ttf_opened = changed(ttf, ttf_size), woff_opened = changed(woff, woff_size),
        woff2_opened = changed(woff2, woff2_size), cff_opened = changed(cff, cff_size),
        inside = changed_inside(woff2, woff2_size, 400);
    printf("freetype-test: changed bytes, files opened: TTF %d, WOFF %d, WOFF2 %d, CFF %d, WOFF2 inside %d\n",
           ttf_opened, woff_opened, woff2_opened, cff_opened, inside);
    check(ttf_opened == 252 && woff_opened == 24 && woff2_opened == 53 && cff_opened == 230 && inside == 381);

    /* Sizes no font has: refused before anything that size is made. */
    uint8_t *copy = malloc(woff2_size > woff_size ? woff2_size : woff_size);
    if (copy) {
        /* WOFF2's totalSfntSize is an estimate FreeType holds to 64
         * times the file's size: the file opens, using no more. */
        memcpy(copy, woff2, woff2_size);
        memcpy(copy + 16, "\xFF\xFF\xFF\xF0", 4);
        long before = live_bytes, overall = peak_bytes;
        peak_bytes = live_bytes;
        check(try_font(copy, woff2_size));
        check(peak_bytes - before < 64L * (long)woff2_size + (1L << 20));
        if (overall > peak_bytes)
            peak_bytes = overall;
        memcpy(copy, woff, woff_size);
        memcpy(copy + 16, "\xFF\xFF\xFF\xF0", 4);
        check(!try_font(copy, woff_size));
        memcpy(copy, woff, woff_size);
        memcpy(copy + 44 + 12, "\x7F\xFF\xFF\xF0", 4); /* the first table's origLength */
        check(!try_font(copy, woff_size));
        free(copy);
    }
    check(copy != NULL);
}

int main(void) {
    port_start();
    check(!FT_New_Library(&counting, &lib));
    if (!lib)
        return port_done();
    FT_Add_Default_Modules(lib);
    FT_Set_Default_Properties(lib);

    size_t ttf_size = 0, woff_size = 0, woff2_size = 0, cff_size = 0;
    uint8_t *ttf = read_file("DejaVuSans.ttf", &ttf_size), *woff = read_file("RedHatText-Regular.woff", &woff_size),
            *woff2 = read_file("RedHatText-Regular.woff2", &woff2_size), *cff = read_file("FoxitSerif.pfb", &cff_size);
    check(ttf && woff && woff2 && cff && ttf_size == 759720 && woff_size == 35980 && woff2_size == 28169
          && cff_size == 19469);

    library();
    made_fonts();
    if (ttf && woff && woff2 && cff) {
        dejavu(ttf, ttf_size);
        cff_font(cff, cff_size);
        redhat(woff, woff_size, woff2, woff2_size);
        hostile(ttf, ttf_size, woff, woff_size, woff2, woff2_size, cff, cff_size);
    }
    long peak = peak_bytes;
    printf("freetype-test: peak %ld bytes, %ld allocations refused\n", peak, refused_allocations);
    check(refused_allocations == 0 && peak < 64L * 1024 * 1024);
    FT_Done_Library(lib);
    check(live_blocks == 0 && live_bytes == 0);
    free(ttf);
    free(woff);
    free(woff2);
    free(cff);
    return port_done();
}
