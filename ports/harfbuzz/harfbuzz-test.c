/* harfbuzz-test.c - HarfBuzz on TheTaaJ (ports/harfbuzz, webkit-1), run
 * in a boot by tools/port-boot-test.sh with the files and nothing else,
 * beside upstream's shaping tests and their fonts (tests/ and fonts/, as
 * released in test/shape/data/in-house; aots/ and trt/, its aots and
 * text-rendering-tests), upstream's fuzzing corpus
 * (fuzz/, test/fuzzing/fonts), upstream's OpenType MATH test font, and
 * TheTaaJ's DejaVu Sans and Noto Sans Devanagari:
 *
 *   - first, from a cold start: four threads shaping at once, WebKit's
 *     way and HarfBuzz's own on two faces they share, against known
 *     answers;
 *   - the library is the one built: its version, the features
 *     hb-features.h says (ICU in; FreeType, Graphite, GLib and the rest
 *     out), its shapers, face loaders and font functions (HarfBuzz's
 *     own, nothing else);
 *   - hb-icu: ICU's script codes both ways, and ICU's Unicode functions
 *     agreeing with HarfBuzz's own on every code point;
 *   - upstream's shaping test files that its meson.build runs (all 97
 *     in-house, all 128 aots, 78 of text-rendering-tests' 94), read and
 *     run as upstream's run-tests.py runs them with hb-shape (each run as
 *     hb-shape shapes it, with the options it takes), the output
 *     compared with the expected; the number of runs, passes and skips
 *     pinned to upstream's own run-tests.py with hb-shape of this
 *     release, built as this one is;
 *   - WebKit's way (WebCore's SkiaHarfBuzzFont and
 *     ComplexTextControllerSkia): a face on the font's bytes, or made
 *     table by table from writable copies; a sub-font carrying WebKit's own font functions
 *     (glyphs from the parent, advances and extents as Skia gives them,
 *     in 16.16), scaled to the font size; UTF-16 text shaped with its
 *     context at the cluster level CHARACTERS; and HarfBuzz's own
 *     functions on the same fonts: Latin ligatures and kerning (and
 *     without), Hebrew points, Arabic joining, Devanagari conjuncts; the
 *     natural writing direction (and a script without one); CSS font
 *     features and the order of WebKit's kern feature among them; a
 *     variable font at a design position set on the parent; Skia's
 *     color flag, asked of WebKit's variation function directly; font
 *     sizes from 0 to a million;
 *   - OpenType MATH, as WebCore's MathML asks for it (constants, italics
 *     correction, variants and assemblies paged as getMathVariants pages
 *     them, mirrored glyphs), against upstream's test font and DejaVu
 *     Sans;
 *   - hostile input: fonts with bytes changed in their table directory
 *     or a table (GSUB, GPOS, GDEF, cmap, morx, kerx, ankr, trak, kern,
 *     MATH, fvar, avar, gvar, HVAR, glyf, hhea, OS/2, head, maxp), or cut
 *     short, shaped WebKit's way (on the bytes or table by table, at
 *     ordinary and extreme sizes, under varied scripts, kerning and CSS
 *     features) and HarfBuzz's own (a variable font at random
 *     coordinates), and their MATH asked everything; random UTF-16
 *     (lone surrogates, controls, marks, joiners, selectors) in many
 *     scripts, under random scripts, languages, directions, cluster
 *     levels and features; mark storms;
 *     upstream's fuzzing corpus, run as upstream's hb-shape-fuzzer runs
 *     it (with its test_font, every hb-ot query) and WebKit's way. Each
 *     shapes without harm and the buffers stay whole, in counts pinned
 *     on both machines. */
#define PORT_TEST "harfbuzz-test"
#include "port-test.h"

#include <dirent.h>
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <hb.h>
#include <hb-features.h> /* after hb.h, which it needs */
#include <hb-icu.h>
#include <hb-ot.h>

#include <unicode/uscript.h>

/* Upstream's test_font (test/api/test-ot-face.c, as released): every
 * hb-ot and hb-aat query on a font, which upstream's hb-shape-fuzzer
 * runs on each corpus file. */
#define TEST_OT_FACE_NO_MAIN 1
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-parameter"
#pragma GCC diagnostic ignored "-Wunused-variable"
#pragma GCC diagnostic ignored "-Wsign-compare"
#pragma GCC diagnostic ignored "-Wmissing-field-initializers"
#include "test-ot-face.c"
#pragma GCC diagnostic pop

/* ---- common ---- */

static char *read_file(const char *name, size_t *size) {
    FILE *file = fopen(name, "rb");
    if (!file)
        return NULL;
    size_t capacity = 65536, used = 0, n;
    char *data = malloc(capacity + 1);
    while (data && (n = fread(data + used, 1, capacity - used, file)) > 0) {
        used += n;
        if (used == capacity) {
            char *more = realloc(data, capacity * 2 + 1);
            if (!more) {
                free(data);
                data = NULL;
                break;
            }
            data = more;
            capacity *= 2;
        }
    }
    if (ferror(file)) {
        free(data);
        data = NULL;
    }
    fclose(file);
    if (data) {
        data[used] = 0;
        if (size)
            *size = used;
    }
    return data;
}

static int compare_names(const void *a, const void *b) {
    return strcmp(*(char *const *)a, *(char *const *)b);
}

/* The names in DIRECTORY (not . or ..), sorted, in *NAMES (each and the
 * array malloc'd); gives their number, or -1 if it cannot be read
 * whole. */
static int list_directory(const char *directory, char ***names) {
    *names = NULL;
    DIR *dir = opendir(directory);
    if (!dir)
        return -1;
    int count = 0, capacity = 0, whole_list = 1;
    struct dirent *entry;
    while ((errno = 0, entry = readdir(dir))) {
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0)
            continue;
        if (count == capacity) {
            int more_capacity = capacity ? capacity * 2 : 256;
            char **more = realloc(*names, (size_t)more_capacity * sizeof *more);
            if (!more) {
                whole_list = 0;
                break;
            }
            *names = more;
            capacity = more_capacity;
        }
        size_t length = strlen(entry->d_name) + 1;
        if (!((*names)[count] = malloc(length))) {
            whole_list = 0;
            break;
        }
        memcpy((*names)[count++], entry->d_name, length);
    }
    if (whole_list && errno) /* readdir's end, or its error */
        whole_list = 0;
    closedir(dir);
    if (!whole_list) {
        for (int i = 0; i < count; i++)
            free((*names)[i]);
        free(*names);
        *names = NULL;
        return -1;
    }
    if (*names)
        qsort(*names, (size_t)count, sizeof **names, compare_names);
    return count;
}

static void free_names(char **names, int count) {
    for (int i = 0; i < count; i++)
        free(names[i]);
    free(names);
}

static void face_destroy(void *face) {
    hb_face_destroy(face);
}

/* A table of the face in USER_DATA, as WebKit's SkiaHarfBuzzFont gives
 * tables when Skia has no font file in memory: a copy of its bytes
 * (SkTypeface::copyTableData), handed over WRITABLE, which lets
 * HarfBuzz's sanitizer mend it in place; none for a table the font
 * lacks. */
static hb_blob_t *table_of(hb_face_t *face, hb_tag_t tag, void *user_data) {
    (void)face;
    hb_blob_t *table = hb_face_reference_table(user_data, tag);
    unsigned length = 0;
    const char *data = hb_blob_get_data(table, &length);
    char *copy = length ? malloc(length) : NULL;
    if (copy)
        memcpy(copy, data, length);
    hb_blob_destroy(table);
    return copy ? hb_blob_create(copy, length, HB_MEMORY_MODE_WRITABLE, copy, free) : NULL;
}

/* Whether a shaped buffer is whole: a position for each glyph, every
 * cluster inside START..END; with MONOTONE set, clusters in order for
 * the direction (asked at the monotone cluster levels, and of a few
 * shapes at CHARACTERS known to keep their order: the edge cases of
 * WebKit's way). */
static int whole(hb_buffer_t *buffer, unsigned start, unsigned end, int monotone) {
    unsigned n = hb_buffer_get_length(buffer), m;
    hb_glyph_info_t *info = hb_buffer_get_glyph_infos(buffer, NULL);
    hb_buffer_get_glyph_positions(buffer, &m);
    if (m != n || (n && !info))
        return 0;
    int backward = HB_DIRECTION_IS_BACKWARD(hb_buffer_get_direction(buffer));
    for (unsigned i = 0; i < n; i++) {
        if (info[i].cluster < start || info[i].cluster >= end)
            return 0;
        if (monotone && i && (backward ? info[i].cluster > info[i - 1].cluster : info[i].cluster < info[i - 1].cluster))
            return 0;
    }
    return 1;
}

/* ---- 1. the library ---- */

static void library(void) {
    check(strcmp(hb_version_string(), "15.2.0") == 0);
    check(HB_VERSION_MAJOR == 15 && HB_VERSION_MINOR == 2 && HB_VERSION_MICRO == 0);
    check(hb_version_atleast(15, 2, 0) && !hb_version_atleast(15, 3, 0));
    /* hb-features.h's fifteen: ICU alone. */
#ifdef HB_HAS_ICU
    check(1);
#else
    check(0);
#endif
#if defined(HB_HAS_CAIRO) || defined(HB_HAS_CORETEXT) || defined(HB_HAS_DIRECTWRITE) || defined(HB_HAS_FREETYPE) || \
    defined(HB_HAS_GDI) || defined(HB_HAS_GLIB) || defined(HB_HAS_GOBJECT) || defined(HB_HAS_GRAPHITE) ||          \
    defined(HB_HAS_GPU) || defined(HB_HAS_RASTER) || defined(HB_HAS_SUBSET) || defined(HB_HAS_UNISCRIBE) ||          \
    defined(HB_HAS_VECTOR) || defined(HB_HAS_WASM)
    check(0);
#else
    check(1);
#endif
    const char **shapers = hb_shape_list_shapers();
    check(shapers[0] && strcmp(shapers[0], "ot") == 0 && shapers[1] && strcmp(shapers[1], "fallback") == 0 && !shapers[2]);
    const char **funcs = hb_font_list_funcs();
    check(funcs[0] && strcmp(funcs[0], "ot") == 0 && !funcs[1]);
    const char **loaders = hb_face_list_loaders();
    check(loaders[0] && strcmp(loaders[0], "ot") == 0 && !loaders[1]);
}

/* ---- 2. hb-icu ---- */

static void icu(void) {
    check(hb_icu_script_to_script(USCRIPT_ARABIC) == HB_SCRIPT_ARABIC);
    check(hb_icu_script_to_script(USCRIPT_DEVANAGARI) == HB_SCRIPT_DEVANAGARI);
    check(hb_icu_script_to_script(USCRIPT_HAN) == HB_SCRIPT_HAN);
    check(hb_icu_script_to_script(USCRIPT_INVALID_CODE) == HB_SCRIPT_INVALID);
    check(hb_icu_script_from_script(HB_SCRIPT_HEBREW) == USCRIPT_HEBREW);
    check(hb_icu_script_from_script(HB_SCRIPT_THAI) == USCRIPT_THAI);

    /* ICU's Unicode functions against HarfBuzz's own, on every code
     * point. */
    hb_unicode_funcs_t *by_icu = hb_icu_get_unicode_funcs(), *own = hb_unicode_funcs_get_default();
    check(by_icu != own);
    long differ[6] = {0};
    for (hb_codepoint_t c = 0; c <= 0x10FFFF; c++) {
        if (hb_unicode_general_category(by_icu, c) != hb_unicode_general_category(own, c))
            differ[0]++;
        if (hb_unicode_combining_class(by_icu, c) != hb_unicode_combining_class(own, c))
            differ[1]++;
        if (hb_unicode_mirroring(by_icu, c) != hb_unicode_mirroring(own, c))
            differ[2]++;
        if (hb_unicode_script(by_icu, c) != hb_unicode_script(own, c))
            differ[3]++;
        hb_codepoint_t a1 = 0, b1 = 0, a2 = 0, b2 = 0;
        hb_bool_t d1 = hb_unicode_decompose(by_icu, c, &a1, &b1), d2 = hb_unicode_decompose(own, c, &a2, &b2);
        if (d1 != d2 || (d1 && (a1 != a2 || b1 != b2)))
            differ[4]++;
        /* Composition, of each pair a decomposition gives. */
        if (d2 && b2) {
            hb_codepoint_t x1 = 0, x2 = 0;
            hb_bool_t c1 = hb_unicode_compose(by_icu, a2, b2, &x1), c2 = hb_unicode_compose(own, a2, b2, &x2);
            if (c1 != c2 || (c1 && x1 != x2))
                differ[5]++;
        }
    }
    check(differ[0] == 0 && differ[1] == 0 && differ[2] == 0 && differ[3] == 0 && differ[4] == 0 && differ[5] == 0);
    if (differ[0] || differ[1] || differ[2] || differ[3] || differ[4] || differ[5])
        printf("harfbuzz-test: ICU and HarfBuzz differ: %ld %ld %ld %ld %ld %ld\n", differ[0], differ[1], differ[2], differ[3],
               differ[4], differ[5]);
    /* Spot checks, so that two wrong tables could not agree unseen. */
    check(hb_unicode_general_category(own, 0x0915) == HB_UNICODE_GENERAL_CATEGORY_OTHER_LETTER);
    check(hb_unicode_combining_class(own, 0x0301) == 230 && hb_unicode_combining_class(own, 0x094D) == 9);
    check(hb_unicode_mirroring(own, '(') == ')' && hb_unicode_mirroring(own, 0x226E) == 0x226F);
    check(hb_unicode_script(own, 0x05D0) == HB_SCRIPT_HEBREW && hb_unicode_script(own, 0x0301) == HB_SCRIPT_INHERITED);
    hb_codepoint_t a, b, composed;
    check(hb_unicode_decompose(own, 0x00E9, &a, &b) && a == 'e' && b == 0x0301);
    check(hb_unicode_decompose(own, 0xD55C, &a, &b) && a == 0xD558 && b == 0x11AB);
    check(hb_unicode_compose(own, 0x0627, 0x0653, &composed) && composed == 0x0622);
}

/* ---- 3. upstream's shaping tests, as run-tests.py runs them ---- */

/* A list of words (at most 64), as Python's split gives them. */
struct words {
    char *word[64];
    int count;
};

/* Splits TEXT in place at SEPARATOR, every piece kept (Python's
 * str.split(SEPARATOR)); gives 0 if there are more than 64. */
static int split_exact(char *text, char separator, struct words *out) {
    out->count = 0;
    for (;;) {
        if (out->count == 64)
            return 0;
        out->word[out->count++] = text;
        char *at = strchr(text, separator);
        if (!at)
            return 1;
        *at = 0;
        text = at + 1;
    }
}

static int is_space(char c) {
    return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\v' || c == '\f';
}

/* Splits TEXT in place at runs of white space, no empty words (Python's
 * str.split()); gives 0 if there are more than 64. */
static int split_space(char *text, struct words *out) {
    out->count = 0;
    for (;;) {
        while (is_space(*text))
            text++;
        if (!*text)
            return 1;
        if (out->count == 64)
            return 0;
        out->word[out->count++] = text;
        while (*text && !is_space(*text))
            text++;
        if (*text)
            *text++ = 0;
    }
}

/* TEXT with the white space at both ends taken off (Python's strip). */
static char *strip(char *text) {
    while (is_space(*text))
        text++;
    size_t n = strlen(text);
    while (n && is_space(text[n - 1]))
        text[--n] = 0;
    return text;
}

static int in_list(const char *name, const char *const *list) {
    for (int i = 0; list[i]; i++)
        if (strcmp(name, list[i]) == 0)
            return 1;
    return 0;
}

/* A list of backend names (shapers, face loaders, font functions). */
struct names {
    char name[8][16];
    int count;
};

static void names_set(struct names *n, const char *const *list) {
    n->count = 0;
    for (int i = 0; list[i] && n->count < 8; i++)
        snprintf(n->name[n->count++], sizeof n->name[0], "%s", list[i]);
}

/* hb-shape's encode_unicodes (util/text-options.hh): hexadecimal numbers
 * between any of its delimiters, written as UTF-8 into OUT (U+0000 as a
 * NUL byte, as hb-shape keeps it: the length, into *LENGTH, counts it);
 * gives 0 for what it would refuse, and for a code point UTF-8 cannot
 * hold (glib writes those; none of the tests has one). A lone "*" is
 * taken only when STAR is set: hb-shape takes it for --unicodes alone,
 * and its --unicodes-before and --unicodes-after refuse it. */
static int encode_unicodes(const char *text, int star, char *out, size_t size, size_t *length) {
    static const char delimiters[] = "<+-|>{},;&#\\xXuUnNiI\n\t\v\f\r ";
    size_t used = 0;
    if (star && strcmp(text, "*") == 0) {
        snprintf(out, size, "*");
        *length = 1;
        return 1;
    }
    while (*text) {
        while (*text && strchr(delimiters, *text))
            text++;
        if (!*text)
            break;
        char *end;
        unsigned long u = strtoul(text, &end, 16);
        if (end == text || u > 0x10FFFF || (u >= 0xD800 && u <= 0xDFFF) || used + 5 > size)
            return 0;
        if (u < 0x80) {
            out[used++] = (char)u;
        } else if (u < 0x800) {
            out[used++] = (char)(0xC0 | (u >> 6));
            out[used++] = (char)(0x80 | (u & 0x3F));
        } else if (u < 0x10000) {
            out[used++] = (char)(0xE0 | (u >> 12));
            out[used++] = (char)(0x80 | ((u >> 6) & 0x3F));
            out[used++] = (char)(0x80 | (u & 0x3F));
        } else {
            out[used++] = (char)(0xF0 | (u >> 18));
            out[used++] = (char)(0x80 | ((u >> 12) & 0x3F));
            out[used++] = (char)(0x80 | ((u >> 6) & 0x3F));
            out[used++] = (char)(0x80 | (u & 0x3F));
        }
        text = end;
    }
    out[used] = 0;
    *length = used;
    return 1;
}

/* hb-shape's options (util/shape-options.hh, font-options.hh,
 * face-options.hh, shape-format.hh, text-options.hh): the ones the
 * tests use and their neighbours. */
struct shape_options {
    const char *direction, *language, *script;
    int bot, eot, preserve_default_ignorables, remove_default_ignorables, verify, unsafe_to_concat, safe_to_insert_tatweel;
    int utf8_clusters, normalize_glyphs;
    hb_codepoint_t invisible_glyph, not_found_glyph, not_found_variation_selector_glyph;
    int cluster_level;
    hb_feature_t features[64];
    unsigned features_count;
    const char *shapers[8];
    char shaper_names[64];
    int have_shapers;
    hb_variation_t variations[32];
    unsigned variations_count;
    double font_size_x, font_size_y;
    int font_size_upem; /* the size: the face's upem */
    int x_ppem, y_ppem;
    double ptem, x_embolden, y_embolden, slant;
    int embolden_in_place, sub_font;
    unsigned face_index, named_instance;
    const char *face_loader, *font_funcs;
    int show_glyph_names, show_positions, show_advances, show_clusters, show_extents, show_flags;
    int single_par; /* the text one paragraph, never cut at its newlines */
    char before[1024], after[1024];
    int have_before, have_after;
    size_t before_length, after_length;
};

/* hb-shape's parse_features and parse_variations: quotes round the whole
 * taken off (features), then the pieces between commas and spaces, each
 * one the library cannot read passed over. */
static int parse_features(char *s, struct shape_options *o) {
    size_t l = strlen(s);
    o->features_count = 0;
    if (l && s[0] == s[l - 1] && (s[0] == '"' || s[0] == '\'')) {
        s[l - 1] = 0;
        s++;
    }
    for (char *p = s; p && *p;) {
        char *end = strpbrk(p, ", ");
        if (o->features_count == 64)
            return 0;
        if (hb_feature_from_string(p, end ? (int)(end - p) : -1, &o->features[o->features_count]))
            o->features_count++;
        p = end ? end + 1 : NULL;
    }
    return 1;
}

static int parse_variations(char *s, struct shape_options *o) {
    o->variations_count = 0;
    for (char *p = s; p && *p;) {
        char *end = strpbrk(p, ", ");
        if (o->variations_count == 32)
            return 0;
        if (hb_variation_from_string(p, end ? (int)(end - p) : -1, &o->variations[o->variations_count]))
            o->variations_count++;
        p = end ? end + 1 : NULL;
    }
    return 1;
}

/* One or two numbers, between spaces or commas (hb-shape's sscanf with
 * "%lf%*[ ,]%lf"); gives how many, 0 for none. */
static int two_numbers(const char *s, double *x, double *y) {
    char *end;
    *x = strtod(s, &end);
    if (end == s)
        return 0;
    const char *gap = end;
    while (*gap == ' ' || *gap == ',')
        gap++;
    if (gap == end)
        return 1;
    char *end2;
    double second = strtod(gap, &end2);
    if (end2 == gap)
        return 1;
    *y = second;
    return 2;
}

static int parse_int(const char *s, long long low, long long high, long long *value) {
    char *end;
    long long v = strtoll(s, &end, 10);
    if (end == s || *end || v < low || v > high)
        return 0;
    *value = v;
    return 1;
}

static int parse_double(const char *s, double *value) {
    char *end;
    *value = strtod(s, &end);
    return end != s && !*end;
}

/* hb-shape's options that take no value. */
static const char *const flag_names[] = {"bot", "eot", "preserve-default-ignorables", "remove-default-ignorables",
                                         "verify", "unsafe-to-concat", "safe-to-insert-tatweel", "utf8-clusters",
                                         "normalize-glyphs", "show-extents", "show-flags", "sub-font",
                                         "no-glyph-names", "no-positions", "no-advances", "no-clusters", "ned",
                                         "single-par", NULL};

/* Reads one hb-shape option ("--name" or "--name=value", changed in
 * place) into O; gives 0 for one this harness does not know or cannot
 * read, which fails the run. */
static int shape_option(char *option, struct shape_options *o) {
    char *value = strchr(option, '=');
    if (value)
        *value++ = 0;
    if (strncmp(option, "--", 2) != 0)
        return 0;
    const char *name = option + 2;
    long long n;
    double x, y;
    int *const flag_on[] = {&o->bot, &o->eot, &o->preserve_default_ignorables, &o->remove_default_ignorables,
                            &o->verify, &o->unsafe_to_concat, &o->safe_to_insert_tatweel, &o->utf8_clusters,
                            &o->normalize_glyphs, &o->show_extents, &o->show_flags, &o->sub_font};
    int *const flag_off[] = {&o->show_glyph_names, &o->show_positions, &o->show_advances, &o->show_clusters};
    for (int i = 0; flag_names[i]; i++) {
        if (strcmp(name, flag_names[i]) != 0)
            continue;
        if (value)
            return 0;
        if (i < 12)
            *flag_on[i] = 1;
        else if (i < 16)
            *flag_off[i - 12] = 0;
        else if (i == 16)
            o->show_clusters = o->show_advances = 0; /* --ned */
        else
            o->single_par = 1;
        return 1;
    }
    if (!value)
        return 0;
    if (strcmp(name, "direction") == 0) {
        o->direction = value;
    } else if (strcmp(name, "language") == 0) {
        o->language = value;
    } else if (strcmp(name, "script") == 0) {
        o->script = value;
    } else if (strcmp(name, "features") == 0) {
        return parse_features(value, o);
    } else if (strcmp(name, "variations") == 0) {
        return parse_variations(value, o);
    } else if (strcmp(name, "shaper") == 0 || strcmp(name, "shapers") == 0) {
        /* parse_shapers: each must be one the library has. */
        if (strlen(value) >= sizeof o->shaper_names)
            return 0;
        snprintf(o->shaper_names, sizeof o->shaper_names, "%s", value);
        struct words list;
        if (!split_exact(o->shaper_names, ',', &list) || list.count > 7)
            return 0;
        for (int i = 0; i < list.count; i++) {
            if (!in_list(list.word[i], hb_shape_list_shapers()))
                return 0;
            o->shapers[i] = list.word[i];
        }
        o->shapers[list.count] = NULL;
        o->have_shapers = 1;
    } else if (strcmp(name, "cluster-level") == 0) {
        if (!parse_int(value, 0, 3, &n))
            return 0;
        o->cluster_level = (int)n;
    } else if (strcmp(name, "invisible-glyph") == 0 || strcmp(name, "not-found-glyph") == 0 ||
               strcmp(name, "not-found-variation-selector-glyph") == 0) {
        if (!parse_int(value, INT32_MIN, INT32_MAX, &n))
            return 0;
        hb_codepoint_t glyph = (hb_codepoint_t)(int32_t)n;
        if (strcmp(name, "invisible-glyph") == 0)
            o->invisible_glyph = glyph;
        else if (strcmp(name, "not-found-glyph") == 0)
            o->not_found_glyph = glyph;
        else
            o->not_found_variation_selector_glyph = glyph;
    } else if (strcmp(name, "font-size") == 0) {
        if (strcmp(value, "upem") == 0) {
            o->font_size_upem = 1;
        } else {
            int got = two_numbers(value, &x, &y);
            if (!got)
                return 0;
            o->font_size_x = x;
            o->font_size_y = got == 2 ? y : x;
            o->font_size_upem = 0;
        }
    } else if (strcmp(name, "font-ppem") == 0) {
        int got = two_numbers(value, &x, &y);
        if (!got || x != (int)x || (got == 2 && y != (int)y))
            return 0;
        o->x_ppem = (int)x;
        o->y_ppem = got == 2 ? (int)y : (int)x;
    } else if (strcmp(name, "font-ptem") == 0) {
        return parse_double(value, &o->ptem);
    } else if (strcmp(name, "font-bold") == 0 || strcmp(name, "font-grade") == 0) {
        int got = two_numbers(value, &x, &y);
        if (!got)
            return 0;
        o->embolden_in_place = strcmp(name, "font-grade") == 0;
        o->x_embolden = x;
        o->y_embolden = got == 2 ? y : x;
    } else if (strcmp(name, "font-slant") == 0) {
        return parse_double(value, &o->slant);
    } else if (strcmp(name, "face-index") == 0 || strcmp(name, "named-instance") == 0) {
        if (!parse_int(value, 0, INT32_MAX, &n))
            return 0;
        if (name[1] == 'a')
            o->face_index = (unsigned)n;
        else
            o->named_instance = (unsigned)n;
    } else if (strcmp(name, "face-loader") == 0) {
        o->face_loader = value;
    } else if (strcmp(name, "font-funcs") == 0) {
        o->font_funcs = value;
    } else if (strcmp(name, "unicodes-before") == 0) {
        if (o->have_before) /* hb-shape refuses a context given twice */
            return 0;
        o->have_before = encode_unicodes(value, 0, o->before, sizeof o->before, &o->before_length);
        return o->have_before;
    } else if (strcmp(name, "unicodes-after") == 0) {
        if (o->have_after)
            return 0;
        o->have_after = encode_unicodes(value, 0, o->after, sizeof o->after, &o->after_length);
        return o->have_after;
    } else {
        return 0;
    }
    return 1;
}

static void options_default(struct shape_options *o) {
    memset(o, 0, sizeof *o);
    o->not_found_variation_selector_glyph = HB_CODEPOINT_INVALID;
    o->font_size_upem = 1;
    o->named_instance = HB_FONT_NO_VAR_NAMED_INSTANCE;
    o->show_glyph_names = o->show_positions = o->show_advances = o->show_clusters = 1;
}

/* BUFFER serialized as hb-shape prints it (shape-format.hh), appended
 * to OUT; gives 0 if it does not fit. */
static int serialize_all(hb_buffer_t *buffer, hb_font_t *font, hb_buffer_serialize_flags_t flags, char *out, size_t size) {
    unsigned glyphs = hb_buffer_get_length(buffer), start = 0;
    size_t used = strlen(out);
    while (start < glyphs) {
        char piece[32768];
        unsigned consumed = 0;
        start += hb_buffer_serialize(buffer, start, glyphs, piece, sizeof piece, &consumed, font,
                                     HB_BUFFER_SERIALIZE_FORMAT_TEXT, flags);
        if (!consumed)
            break;
        if (used + consumed >= size)
            return 0;
        memcpy(out + used, piece, consumed + 1);
        used += consumed;
    }
    return 1;
}

/* One hb-shape run: FONT_FILE, the options in O, TEXT (UTF-8, TEXT_LENGTH
 * bytes); the line hb-shape would print, without its newline, in OUT.
 * Gives 0 when hb-shape could not have printed it (the face does not
 * load, the font functions are refused), 2 when it shaped but the line
 * does not fit (a run whose answer is "*", any output, needs no more). */
static int hb_shape_run(const char *font_file, const struct shape_options *o, const char *text, size_t text_length, char *out,
                        size_t size) {
    out[0] = 0;
    hb_face_t *face = hb_face_create_from_file_or_fail_using(font_file, o->face_index, o->face_loader);
    if (!face) {
        snprintf(out, size, "(no face: %s)", font_file);
        return 0;
    }
    /* font_options_t::post_parse */
    hb_font_t *font = o->font_funcs ? hb_font_create_without_funcs_or_fail(face) : hb_font_create(face);
    if (!font)
        font = hb_font_get_empty();
    double size_x = o->font_size_upem ? hb_face_get_upem(face) : o->font_size_x;
    double size_y = o->font_size_upem ? hb_face_get_upem(face) : o->font_size_y;
    hb_font_set_ppem(font, (unsigned)o->x_ppem, (unsigned)o->y_ppem);
    hb_font_set_ptem(font, (float)o->ptem);
    hb_font_set_synthetic_bold(font, (float)o->x_embolden, (float)o->y_embolden, o->embolden_in_place);
    hb_font_set_synthetic_slant(font, (float)o->slant);
    int scale_x = (int)scalbnf((float)size_x, 0), scale_y = (int)scalbnf((float)size_y, 0);
    hb_font_set_scale(font, scale_x, scale_y);
    if (o->named_instance != HB_FONT_NO_VAR_NAMED_INSTANCE)
        hb_font_set_var_named_instance(font, o->named_instance);
    hb_font_set_variations(font, o->variations, o->variations_count);
    int ok = 1;
    if (o->font_funcs && !hb_font_set_funcs_using(font, o->font_funcs)) {
        snprintf(out, size, "(font functions %s refused)", o->font_funcs);
        ok = 0;
    }
    if (o->sub_font) {
        hb_font_t *old = font;
        font = hb_font_create_sub_font(old);
        hb_font_set_scale(old, scale_x * 2, scale_y * 2);
        hb_font_destroy(old);
    }
    /* shape_options_t::populate_buffer and setup_buffer: the context
     * goes in as a C string (strlen before, -1 after), so a U+0000 in it
     * ends it there, as in hb-shape. */
    hb_buffer_t *buffer = hb_buffer_create();
    if (o->have_before) {
        unsigned before_length = (unsigned)strlen(o->before);
        hb_buffer_add_utf8(buffer, o->before, (int)before_length, before_length, 0);
    }
    hb_buffer_add_utf8(buffer, text, (int)text_length, 0, (int)text_length);
    if (o->have_after)
        hb_buffer_add_utf8(buffer, o->after, -1, 0, 0);
    if (!o->utf8_clusters) {
        unsigned n = hb_buffer_get_length(buffer);
        hb_glyph_info_t *info = hb_buffer_get_glyph_infos(buffer, NULL);
        for (unsigned i = 0; i < n; i++)
            info[i].cluster = i;
    }
    hb_buffer_set_direction(buffer, hb_direction_from_string(o->direction, -1));
    hb_buffer_set_script(buffer, hb_script_from_string(o->script, -1));
    hb_buffer_set_language(buffer, hb_language_from_string(o->language, -1));
    unsigned flags = HB_BUFFER_FLAG_DEFAULT;
    if (o->bot)
        flags |= HB_BUFFER_FLAG_BOT;
    if (o->eot)
        flags |= HB_BUFFER_FLAG_EOT;
    if (o->verify)
        flags |= HB_BUFFER_FLAG_VERIFY;
    if (o->unsafe_to_concat)
        flags |= HB_BUFFER_FLAG_PRODUCE_UNSAFE_TO_CONCAT;
    if (o->safe_to_insert_tatweel)
        flags |= HB_BUFFER_FLAG_PRODUCE_SAFE_TO_INSERT_TATWEEL;
    if (o->preserve_default_ignorables)
        flags |= HB_BUFFER_FLAG_PRESERVE_DEFAULT_IGNORABLES;
    if (o->remove_default_ignorables)
        flags |= HB_BUFFER_FLAG_REMOVE_DEFAULT_IGNORABLES;
    hb_buffer_set_flags(buffer, (hb_buffer_flags_t)flags);
    hb_buffer_set_invisible_glyph(buffer, o->invisible_glyph);
    hb_buffer_set_not_found_glyph(buffer, o->not_found_glyph);
    hb_buffer_set_not_found_variation_selector_glyph(buffer, o->not_found_variation_selector_glyph);
    hb_buffer_set_cluster_level(buffer, (hb_buffer_cluster_level_t)o->cluster_level);
    hb_buffer_guess_segment_properties(buffer);
    /* shape_options_t::shape, then shape_output_t */
    if (ok) {
        if (!hb_shape_full(font, buffer, o->features, o->features_count, o->have_shapers ? o->shapers : NULL)) {
            snprintf(out, size, "error: Shaping failed.");
        } else {
            if (o->normalize_glyphs)
                hb_buffer_normalize_glyphs(buffer);
            unsigned serialize = HB_BUFFER_SERIALIZE_FLAG_DEFAULT;
            if (!o->show_glyph_names)
                serialize |= HB_BUFFER_SERIALIZE_FLAG_NO_GLYPH_NAMES;
            if (!o->show_clusters)
                serialize |= HB_BUFFER_SERIALIZE_FLAG_NO_CLUSTERS;
            if (!o->show_positions)
                serialize |= HB_BUFFER_SERIALIZE_FLAG_NO_POSITIONS;
            if (!o->show_advances)
                serialize |= HB_BUFFER_SERIALIZE_FLAG_NO_ADVANCES;
            if (o->show_extents)
                serialize |= HB_BUFFER_SERIALIZE_FLAG_GLYPH_EXTENTS;
            if (o->show_flags)
                serialize |= HB_BUFFER_SERIALIZE_FLAG_GLYPH_FLAGS;
            if (!serialize_all(buffer, font, (hb_buffer_serialize_flags_t)serialize, out, size)) {
                snprintf(out, size, "(output too long)");
                ok = 2;
            }
        }
    }
    hb_buffer_destroy(buffer);
    hb_font_destroy(font);
    hb_face_destroy(face);
    return ok;
}

/* run-tests.py's second look when the glyphs differ and the output
 * names glyphs by number: hb-shape FONT_FILE --glyphs --no-glyph-names
 * GLYPHS (the font at its upem, HarfBuzz's own functions, face 0), into
 * OUT. */
static void glyphs_without_names(const char *font_file, const char *glyphs, char *out, size_t size) {
    out[0] = 0;
    hb_face_t *face = hb_face_create_from_file_or_fail(font_file, 0);
    if (!face)
        return;
    hb_font_t *font = hb_font_create(face);
    hb_buffer_t *buffer = hb_buffer_create();
    hb_buffer_set_not_found_variation_selector_glyph(buffer, HB_CODEPOINT_INVALID);
    hb_buffer_guess_segment_properties(buffer);
    size_t len = strlen(glyphs);
    char *text = malloc(len + 2);
    if (text) {
        memcpy(text, glyphs, len + 1);
        if (len && text[len - 1] != ']') /* hb-shape closes the list */
            memcpy(text + len, "]", 2);
        hb_buffer_deserialize_glyphs(buffer, text, -1, NULL, font, HB_BUFFER_SERIALIZE_FORMAT_TEXT);
        if (!strchr(text, '+') && !strchr(text, '@')) {
            unsigned count;
            hb_direction_t direction = hb_buffer_get_direction(buffer);
            hb_glyph_info_t *info = hb_buffer_get_glyph_infos(buffer, &count);
            hb_glyph_position_t *pos = hb_buffer_get_glyph_positions(buffer, &count);
            for (unsigned i = 0; i < count; i++)
                hb_font_get_glyph_advance_for_direction(font, info[i].codepoint, direction, &pos[i].x_advance,
                                                        &pos[i].y_advance);
        }
        if (!serialize_all(buffer, font, HB_BUFFER_SERIALIZE_FLAG_NO_GLYPH_NAMES, out, size))
            out[0] = 0;
        free(text);
    }
    hb_buffer_destroy(buffer);
    hb_font_destroy(font);
    hb_face_destroy(face);
}

static int runs, runs_passed, runs_skipped, runs_numbered, second_looks;
/* The set of test files being run: its directory on the disk, "" for
 * the in-house set (tests/ and fonts/ at the top), else "aots/" or
 * "trt/", each with its own tests/ and fonts/. */
static const char *set_directory = "";

/* A directive (without its @ and comment): sets the file's shapers, face
 * loaders or font functions; gives 0 for one run-tests.py does not
 * know. (run-tests.py's nested loops over loaders, shapers and font
 * functions rebind the names they test for, so an inner list is walked
 * whole only on the first pass of the loops outside it, and later passes
 * reuse its last name. With this build there is one loader and one
 * shaper, so only font functions are ever a list, in the innermost loop,
 * and the difference never shows; this harness does not copy it.) */
static int directive(const char *line, struct names *shapers, struct names *loaders, struct names *funcs) {
    static const char *const whats[3] = {"shaper", "face-loader", "font-funcs"};
    static const char *const plurals[3] = {"shapers", "face-loaders", "font-funcs"};
    struct names *lists[3] = {shapers, loaders, funcs};
    const char *const *supported[3] = {hb_shape_list_shapers(), hb_face_list_loaders(), hb_font_list_funcs()};
    int consumed = 0;
    for (int w = 0; w < 3; w++) {
        if (strncmp(line, whats[w], strlen(whats[w])) != 0 && strncmp(line, plurals[w], strlen(plurals[w])) != 0)
            continue;
        char copy[512];
        if (strlen(line) >= sizeof copy)
            return 0;
        snprintf(copy, sizeof copy, "%s", line);
        struct words halves, values;
        if (!split_exact(copy, '=', &halves) || halves.count != 2 || !split_exact(strip(halves.word[1]), ',', &values))
            return 0;
        size_t command_length = strlen(halves.word[0]);
        struct names chosen = {.count = 0};
        if (command_length && halves.word[0][command_length - 1] == '-') {
            for (int s = 0; supported[w][s]; s++) {
                int excluded = 0;
                for (int v = 0; v < values.count; v++)
                    excluded |= strcmp(supported[w][s], values.word[v]) == 0;
                if (!excluded && chosen.count < 8)
                    snprintf(chosen.name[chosen.count++], sizeof chosen.name[0], "%s", supported[w][s]);
            }
        } else {
            for (int v = 0; v < values.count; v++)
                if (in_list(values.word[v], supported[w]) && chosen.count < 8)
                    snprintf(chosen.name[chosen.count++], sizeof chosen.name[0], "%s", values.word[v]);
        }
        *lists[w] = chosen;
        consumed = 1;
    }
    return consumed;
}

/* One test line (changed in place), run as run-tests.py runs it. */
static void test_line(const char *file, char *line, int comment, const struct names *all_shapers,
                      const struct names *all_loaders, const struct names *all_funcs) {
    static char original[16384];
    snprintf(original, sizeof original, "%s", line);
    struct words fields;
    if (!split_exact(line, ';', &fields) || fields.count != 4) {
        printf("harfbuzz-test: %s: a line run-tests.py cannot read: %s\n", file, original);
        check(0);
        return;
    }
    const char *font = fields.word[0], *expected = fields.word[3];
    if (font[0] == '/' || (font[0] == '"' && font[1] == '/')) {
        runs_skipped++; /* a font of another system, not here: skipped */
        return;
    }
    if (comment)
        return;
    if (strncmp(font, "../fonts/", 9) != 0 || strchr(font + 9, '/') || strstr(font + 9, "..")) {
        printf("harfbuzz-test: %s: a font outside fonts/: %s\n", file, font);
        check(0);
        return;
    }
    char font_file[512];
    snprintf(font_file, sizeof font_file, "%sfonts/%s", set_directory, font + 9);
    struct words options;
    if (!split_space(fields.word[1], &options)) {
        printf("harfbuzz-test: %s: too many options: %s\n", file, original);
        check(0);
        return;
    }
    /* The backends the line names (run-tests.py takes them out). */
    const char *shaper = NULL, *loader = NULL, *funcs = NULL;
    char *kept[64];
    int kept_count = 0;
    static const char *const whats[3] = {"--shaper", "--face-loader", "--font-funcs"};
    for (int i = 0; i < options.count; i++) {
        int consumed = 0;
        for (int w = 0; w < 3 && !consumed; w++) {
            if (strncmp(options.word[i], whats[w], strlen(whats[w])) != 0)
                continue;
            const char *backend = strchr(options.word[i], '=');
            if (backend) {
                backend++;
            } else if (i + 1 < options.count) {
                backend = options.word[++i]; /* the next word */
            } else {
                printf("harfbuzz-test: %s: a backend without its name: %s\n", file, original);
                check(0);
                return;
            }
            const char *const *supported = w == 0 ? hb_shape_list_shapers() : w == 1 ? hb_face_list_loaders() : hb_font_list_funcs();
            if (!in_list(backend, supported)) {
                runs_skipped++;
                runs_numbered++;
                return;
            }
            if (w == 0)
                shaper = backend;
            else if (w == 1)
                loader = backend;
            else
                funcs = backend;
            consumed = 1;
        }
        if (!consumed)
            kept[kept_count++] = options.word[i];
    }
    static char text[8192];
    size_t text_length;
    if (!encode_unicodes(fields.word[2], 1, text, sizeof text, &text_length)) {
        printf("harfbuzz-test: %s: characters this harness cannot read: %s\n", file, original);
        check(0);
        return;
    }
    for (int l = 0; l < (loader ? 1 : all_loaders->count); l++) {
        const char *this_loader = loader ? loader : all_loaders->name[l];
        for (int s = 0; s < (shaper ? 1 : all_shapers->count); s++) {
            const char *this_shaper = shaper ? shaper : all_shapers->name[s];
            int is_ot = strcmp(this_shaper, "ot") == 0;
            int funcs_count = funcs ? 1 : is_ot ? all_funcs->count : 1;
            for (int f = 0; f < funcs_count; f++) {
                const char *this_funcs = funcs ? funcs : is_ot ? all_funcs->name[f] : NULL;
                runs_numbered++;
                /* hb-shape FONT --unicodes TEXT OPTIONS --shaper=..
                 * --face-loader=.. [--font-funcs=..] [--verify
                 * --unsafe-to-concat --safe-to-insert-tatweel] */
                struct shape_options o;
                options_default(&o);
                /* Each option as "--name=value": one that takes a value
                 * and has no '=' takes the next word, as GLib's
                 * parser gives it. */
                static char words[64][1024];
                int readable = 1;
                for (int k = 0; k < kept_count && readable; k++) {
                    const char *word = kept[k];
                    int flag = strncmp(word, "--", 2) == 0 && in_list(word + 2, flag_names);
                    int n = 0;
                    if (strchr(word, '=') || flag) {
                        n = snprintf(words[k], sizeof words[k], "%s", word);
                    } else if (k + 1 < kept_count) {
                        n = snprintf(words[k], sizeof words[k], "%s=%s", word, kept[k + 1]);
                        words[k + 1][0] = 0;
                    } else {
                        readable = 0;
                    }
                    readable = readable && n > 0 && (size_t)n < sizeof words[k] && shape_option(words[k], &o);
                    if (!flag && !strchr(word, '='))
                        k++; /* its value, taken */
                }
                char extra[3][64];
                snprintf(extra[0], sizeof extra[0], "--shaper=%s", this_shaper);
                snprintf(extra[1], sizeof extra[1], "--face-loader=%s", this_loader);
                snprintf(extra[2], sizeof extra[2], "--font-funcs=%s", this_funcs ? this_funcs : "");
                readable = readable && shape_option(extra[0], &o) && shape_option(extra[1], &o) &&
                           (!this_funcs || shape_option(extra[2], &o));
                if (strcmp(expected, "*") != 0)
                    o.verify = o.unsafe_to_concat = o.safe_to_insert_tatweel = 1;
                /* hb-shape shapes each line of a text on its own unless
                 * --single-par; this harness shapes it whole, so a
                 * newline without that cannot be read. */
                if (!o.single_par && memchr(text, '\n', text_length))
                    readable = 0;
                if (!readable) {
                    printf("harfbuzz-test: %s: options this harness cannot read: %s\n", file, original);
                    check(0);
                    continue;
                }
                /* Where this harness is stricter than run-tests.py: a "*"
                 * run passes there whatever hb-shape printed, here only
                 * when the face loads and the run shapes; an option value
                 * hb-shape would take loosely (a cluster level past 3,
                 * --font-ppem=12.5, read by sscanf as 12) is refused
                 * here and fails the file. None of the enabled files has
                 * either. */
                static char got[65536], got_ids[65536], expected_ids[65536];
                runs++;
                int ran = hb_shape_run(font_file, &o, text, text_length, got, sizeof got);
                if (ran && strcmp(expected, "*") == 0) {
                    runs_passed++;
                    continue;
                }
                const char *final_got = got, *final_expected = expected;
                if (ran == 1 && strcmp(got, expected) != 0 && strstr(got, "gid")) {
                    second_looks++;
                    glyphs_without_names(font_file, got, got_ids, sizeof got_ids);
                    glyphs_without_names(font_file, expected, expected_ids, sizeof expected_ids);
                    final_got = got_ids;
                    final_expected = expected_ids;
                }
                if (ran == 1 && final_expected[0] && strcmp(final_got, final_expected) == 0)
                    runs_passed++;
                else
                    printf("harfbuzz-test: FAILED %s (%s, %s): %s\n  expected %s\n  got      %s\n", file, this_shaper,
                           this_funcs ? this_funcs : "-", original, expected, got);
            }
        }
    }
}

/* One upstream test file, run as run-tests.py runs it. */
static void shaping_file(const char *name) {
    char path[512];
    snprintf(path, sizeof path, "%stests/%s", set_directory, name);
    char *text = read_file(path, NULL);
    check(text != NULL);
    if (!text) {
        printf("harfbuzz-test: cannot read %s\n", path);
        return;
    }
    /* Each file starts with every font functions this library has, and
     * the shapers and face loaders run-tests.py tests by default: ot. */
    static const char *const ot_only[] = {"ot", NULL};
    struct names shapers, loaders, funcs;
    names_set(&shapers, ot_only);
    names_set(&loaders, ot_only);
    names_set(&funcs, hb_font_list_funcs());
    char *cursor = text;
    while (cursor) {
        char *line = cursor, *newline = strchr(cursor, '\n');
        if (newline) {
            *newline = 0;
            cursor = newline + 1;
        } else {
            cursor = NULL;
        }
        int comment = 0;
        if (line[0] == '#') {
            comment = 1;
            line++;
            if (line[0] == ' ')
                continue;
        }
        line = strip(line);
        if (!line[0])
            continue;
        if (line[0] == '@') {
            char *hash = strchr(line, '#');
            if (hash)
                *hash = 0;
            line = strip(line);
            if (!directive(line + 1, &shapers, &loaders, &funcs)) {
                printf("harfbuzz-test: %s: a directive run-tests.py does not know: %s\n", name, line);
                check(0);
            }
            continue;
        }
        test_line(name, line, comment, &shapers, &loaders, &funcs);
    }
    free(text);
}

/* One set's test files, every one of its FILES of them (the release's
 * meson.build lists them, build-harfbuzz.sh checks), run; its counts
 * into COUNTS: runs, passed, skipped, numbered. */
static void shaping_set(const char *directory, int files, int counts[4]) {
    char **names;
    char tests[64];
    snprintf(tests, sizeof tests, "%stests", directory);
    set_directory = directory;
    int before[4] = {runs, runs_passed, runs_skipped, runs_numbered};
    int count = list_directory(tests, &names), found = 0;
    check(count == files);
    for (int i = 0; i < count; i++) {
        size_t n = strlen(names[i]);
        if (n > 6 && strcmp(names[i] + n - 6, ".tests") == 0) {
            shaping_file(names[i]);
            found++;
        }
    }
    check(found == files);
    free_names(names, count);
    set_directory = "";
    counts[0] = runs - before[0];
    counts[1] = runs_passed - before[1];
    counts[2] = runs_skipped - before[2];
    counts[3] = runs_numbered - before[3];
    printf("harfbuzz-test: upstream's shaping tests%s%.*s: %d files, %d of %d runs passed, %d skipped (%d numbered)\n",
           directory[0] ? " " : "", directory[0] ? (int)strlen(directory) - 1 : 0, directory, found, counts[1], counts[0],
           counts[2], counts[3]);
}

static void shaping_tests(void) {
    /* As upstream's run-tests.py with hb-shape of this release, built as
     * this one is, on each set's files that its meson.build runs:
     * in-house 5661 passed, none failed, 153 skipped, 5669 numbered;
     * aots (every GSUB and GPOS lookup type and format) 276 passed;
     * text-rendering-tests (AAT morx and kern, variations, CFF and CFF2,
     * cmap, OpenType) 437 passed. */
    int counts[4];
    shaping_set("", 97, counts);
    check(counts[0] == 5661 && counts[1] == counts[0] && counts[2] == 153 && counts[3] == 5669);
    shaping_set("aots/", 128, counts);
    check(counts[0] == 276 && counts[1] == counts[0] && counts[2] == 0 && counts[3] == 276);
    shaping_set("trt/", 78, counts);
    check(counts[0] == 437 && counts[1] == counts[0] && counts[2] == 0 && counts[3] == 437);
    printf("harfbuzz-test: %d runs looked at again without glyph names\n", second_looks);
    check(second_looks == 0);
    /* No run needed the second look; it is checked on its own: glyphs
     * by number, with positions and without (then the font's
     * advances). */
    static const char *const looks[][2] = {{"[gid82=0+1253|gid73=1@10,-20+721]", "[82=0+1253|73=1@10,-20+721]"},
                                           {"[gid82|gid73", "[82=0+1253|73=0+721]"}};
    for (int i = 0; i < 2; i++) {
        char out[256];
        glyphs_without_names("DejaVuSans.ttf", looks[i][0], out, sizeof out);
        if (strcmp(out, looks[i][1]) != 0)
            printf("harfbuzz-test: second look at %s: %s\n", looks[i][0], out);
        check(strcmp(out, looks[i][1]) == 0);
    }
}

/* ---- 4. WebKit's way ---- */

/* WebCore's SkiaHarfBuzzFont: a sub-font of the face's font, with
 * WebKit's own font functions on it - glyphs asked of the parent (after
 * WebKit's space and zero-width substitutions), advances and extents as
 * Skia gives them at the font size, in whole pixels (Skia without
 * subpixel positioning) as 16.16. "Skia" here is the parent's own
 * metrics, at its upem, scaled. */
struct webkit_font {
    hb_font_t *font; /* the sub-font */
    float size;
    int color; /* Skia's color-bitmap flag */
    const hb_feature_t *features; /* FontPlatformData::features() */
    unsigned feature_count;
    unsigned long calls[5]; /* nominal, variation, advance, advances, extents */
};

static hb_position_t to_harfbuzz(double value) {
    double v = value * 65536;
    return v >= 2147483647.0 ? INT32_MAX : v <= -2147483648.0 ? INT32_MIN : (hb_position_t)v;
}

static hb_codepoint_t webkit_character(hb_codepoint_t u) {
    if (u == ' ' || u == '\t' || u == '\n' || u == 0xA0)
        return ' '; /* FontCascade::treatAsSpace */
    if (u < 0x20 || (u >= 0x7F && u < 0xA0) || u == 0xAD || u == 0x200B || (u >= 0x200E && u <= 0x200F) ||
        (u >= 0x202A && u <= 0x202E) || u == 0xFEFF)
        return 0x200B; /* treatAsZeroWidthSpaceInComplexScript (U+FFFC is
                          one only on Cocoa platforms) */
    return u;
}

static hb_bool_t webkit_nominal(hb_font_t *font, void *data, hb_codepoint_t u, hb_codepoint_t *glyph, void *user_data) {
    (void)font;
    (void)user_data;
    struct webkit_font *w = data;
    w->calls[0]++;
    return hb_font_get_glyph(hb_font_get_parent(w->font), webkit_character(u), 0, glyph);
}

static hb_bool_t webkit_variation(hb_font_t *font, void *data, hb_codepoint_t u, hb_codepoint_t selector,
                                  hb_codepoint_t *glyph, void *user_data) {
    (void)font;
    (void)user_data;
    struct webkit_font *w = data;
    w->calls[1]++;
    hb_font_t *parent = hb_font_get_parent(w->font);
    u = webkit_character(u);
    if (hb_font_get_glyph(parent, u, selector, glyph))
        return 1;
    if ((selector == 0xFE0F && !w->color) || (selector == 0xFE0E && w->color))
        return 0;
    return hb_font_get_glyph(parent, u, 0, glyph);
}

static double skia_width(struct webkit_font *w, hb_codepoint_t glyph) {
    hb_font_t *parent = hb_font_get_parent(w->font);
    unsigned upem = hb_face_get_upem(hb_font_get_face(parent));
    double width = (double)hb_font_get_glyph_h_advance(parent, glyph) * w->size / upem;
    return floor(width + 0.5); /* SkScalarRoundToInt: no subpixel positioning */
}

static hb_position_t webkit_advance(hb_font_t *font, void *data, hb_codepoint_t glyph, void *user_data) {
    (void)font;
    (void)user_data;
    struct webkit_font *w = data;
    w->calls[2]++;
    return to_harfbuzz(skia_width(w, glyph));
}

static void webkit_advances(hb_font_t *font, void *data, unsigned count, const hb_codepoint_t *glyphs, unsigned glyph_stride,
                            hb_position_t *advances, unsigned advance_stride, void *user_data) {
    (void)font;
    (void)user_data;
    struct webkit_font *w = data;
    w->calls[3]++;
    for (unsigned i = 0; i < count; i++) {
        *advances = to_harfbuzz(skia_width(w, *glyphs));
        glyphs = (const hb_codepoint_t *)(const void *)((const char *)glyphs + glyph_stride);
        advances = (hb_position_t *)(void *)((char *)advances + advance_stride);
    }
}

static hb_bool_t webkit_extents(hb_font_t *font, void *data, hb_codepoint_t glyph, hb_glyph_extents_t *extents,
                                void *user_data) {
    (void)font;
    (void)user_data;
    struct webkit_font *w = data;
    w->calls[4]++;
    hb_font_t *parent = hb_font_get_parent(w->font);
    unsigned upem = hb_face_get_upem(hb_font_get_face(parent));
    hb_glyph_extents_t e = {0, 0, 0, 0};
    hb_font_get_glyph_extents(parent, glyph, &e);
    double k = w->size / upem;
    /* Skia's bounds (y down), rounded out. */
    double left = floor(e.x_bearing * k), top = floor(-e.y_bearing * k);
    double right = ceil(((double)e.x_bearing + e.width) * k), bottom = ceil(-((double)e.y_bearing + e.height) * k);
    extents->x_bearing = to_harfbuzz(left);
    extents->y_bearing = to_harfbuzz(-top);
    extents->width = to_harfbuzz(right - left);
    extents->height = to_harfbuzz(-(bottom - top));
    return 1;
}

static hb_font_funcs_t *webkit_funcs(void) {
    static hb_font_funcs_t *funcs;
    if (!funcs) {
        funcs = hb_font_funcs_create();
        hb_font_funcs_set_nominal_glyph_func(funcs, webkit_nominal, NULL, NULL);
        hb_font_funcs_set_variation_glyph_func(funcs, webkit_variation, NULL, NULL);
        hb_font_funcs_set_glyph_h_advance_func(funcs, webkit_advance, NULL, NULL);
        hb_font_funcs_set_glyph_h_advances_func(funcs, webkit_advances, NULL, NULL);
        hb_font_funcs_set_glyph_extents_func(funcs, webkit_extents, NULL, NULL);
        hb_font_funcs_make_immutable(funcs);
    }
    return funcs;
}

/* SkiaHarfBuzzFont's constructor on a font file's bytes in BLOB: a face
 * on the blob when hb_face_count finds face INDEX in it, else (or with
 * TABLES) one made table by table; the parent font at the typeface's
 * VARIATIONS (Skia's design position, VARIATION_COUNT of them, if any);
 * then the sub-font with WebKit's functions, scaled as scaledFont
 * scales it for SIZE. */
static void webkit_font_open(struct webkit_font *w, hb_blob_t *blob, unsigned index, int tables, float size,
                             const hb_variation_t *variations, unsigned variation_count) {
    memset(w, 0, sizeof *w);
    hb_face_t *face;
    unsigned faces = hb_face_count(blob);
    if (!tables && faces && index < faces) {
        face = hb_face_create(blob, index);
    } else {
        hb_face_t *blob_face = hb_face_create(blob, index);
        face = hb_face_create_for_tables(table_of, blob_face, face_destroy);
    }
    hb_font_t *parent = hb_font_create(face);
    hb_face_destroy(face);
    if (variation_count)
        hb_font_set_variations(parent, variations, variation_count);
    w->font = hb_font_create_sub_font(parent);
    hb_font_destroy(parent);
    hb_font_set_funcs(w->font, webkit_funcs(), w, NULL);
    w->size = size;
    hb_font_set_scale(w->font, to_harfbuzz(size), to_harfbuzz(size));
    hb_font_set_ptem(w->font, size);
}

static void webkit_font_close(struct webkit_font *w) {
    hb_font_destroy(w->font);
    w->font = NULL;
}

/* ComplexTextControllerSkia::collectComplexTextRunsForCharacters on one
 * run: UTF-16 TEXT (LENGTH units), the run START..START+COUNT with the
 * rest as context, at the cluster level CHARACTERS, in LANGUAGE and
 * SCRIPT (ICU's), right to left if RTL is 1, left to right if 0, the
 * script's own direction (hb_script_get_horizontal_direction, WebKit's
 * natural writing direction) if -1; the font's features, after a kern
 * feature that turns kerning off unless KERNING. */
static int webkit_shape(struct webkit_font *w, hb_buffer_t *buffer, const uint16_t *text, int length, unsigned start,
                        int count, const char *language, UScriptCode script, int rtl, int kerning) {
    static const hb_feature_t no_kern = {HB_TAG('k', 'e', 'r', 'n'), 0, 0, (unsigned)-1};
    hb_feature_t features[17];
    unsigned feature_count = 0;
    if (w->feature_count > 16)
        return 0;
    if (!kerning)
        features[feature_count++] = no_kern;
    for (unsigned i = 0; i < w->feature_count; i++)
        features[feature_count++] = w->features[i];
    hb_buffer_reset(buffer);
    hb_buffer_set_cluster_level(buffer, HB_BUFFER_CLUSTER_LEVEL_CHARACTERS);
    hb_buffer_set_language(buffer, hb_language_from_string(language, -1));
    hb_script_t hb_script = hb_icu_script_to_script(script);
    hb_buffer_set_script(buffer, hb_script);
    hb_buffer_set_direction(buffer, rtl < 0 ? hb_script_get_horizontal_direction(hb_script)
                                    : rtl   ? HB_DIRECTION_RTL
                                            : HB_DIRECTION_LTR);
    hb_buffer_add_utf16(buffer, text, length, start, count);
    return hb_shape_full(w->font, buffer, feature_count ? features : NULL, feature_count, NULL) &&
           hb_buffer_allocation_successful(buffer);
}

/* Well-formed UTF-8 (the test's own strings) as UTF-16. */
static int utf16_of(const char *utf8, uint16_t *out, int capacity) {
    int n = 0;
    const unsigned char *s = (const unsigned char *)utf8;
    while (*s && n + 2 <= capacity) {
        uint32_t c;
        if (*s < 0x80) {
            c = *s++;
        } else if ((*s & 0xE0) == 0xC0) {
            c = (uint32_t)(s[0] & 0x1F) << 6 | (s[1] & 0x3F);
            s += 2;
        } else if ((*s & 0xF0) == 0xE0) {
            c = (uint32_t)(s[0] & 0x0F) << 12 | (uint32_t)(s[1] & 0x3F) << 6 | (s[2] & 0x3F);
            s += 3;
        } else {
            c = (uint32_t)(s[0] & 0x07) << 18 | (uint32_t)(s[1] & 0x3F) << 12 | (uint32_t)(s[2] & 0x3F) << 6 | (s[3] & 0x3F);
            s += 4;
        }
        if (c >= 0x10000) {
            out[n++] = (uint16_t)(0xD800 | ((c - 0x10000) >> 10));
            out[n++] = (uint16_t)(0xDC00 | ((c - 0x10000) & 0x3FF));
        } else {
            out[n++] = (uint16_t)c;
        }
    }
    return n;
}

/* The buffer's glyphs as hb-shape prints them. */
static void glyph_string(hb_buffer_t *buffer, hb_font_t *font, char *out, size_t size) {
    out[0] = 0;
    if (!serialize_all(buffer, font, HB_BUFFER_SERIALIZE_FLAG_DEFAULT, out, size))
        snprintf(out, size, "(too long)");
}

/* The font's choices for webkit_shaped: its variations (VARIATIONS,
 * hb_variation_from_string's, comma-separated, or NULL), its features
 * (FEATURES, hb_feature_from_string's, or NULL) and Skia's color flag. */
struct webkit_choices {
    const char *variations, *features;
    int color;
};

/* Up to MAX comma-separated items of TEXT (or none if NULL) read by
 * PARSE into OUT (each SIZE bytes); gives their number, or -1 if one
 * does not read. */
static int parse_list(const char *text, int (*parse)(const char *, int, void *), void *out, size_t size, int max) {
    int n = 0;
    for (const char *p = text, *end; p && *p; p = end ? end + 1 : NULL) {
        end = strchr(p, ',');
        if (n == max || !parse(p, end ? (int)(end - p) : -1, (char *)out + size * (size_t)n))
            return -1;
        n++;
    }
    return n;
}

static int parse_variation(const char *text, int length, void *out) {
    return hb_variation_from_string(text, length, out);
}

static int parse_feature(const char *text, int length, void *out) {
    return hb_feature_from_string(text, length, out);
}

/* TEXT shaped WebKit's way with FONT_FILE at 16 px (the run all of TEXT
 * but its first and last characters, its context; TABLES: the face made
 * table by table) and the font's CHOICES (or none), into OUT; adds the
 * calls of WebKit's functions to CALLS. */
static int webkit_shaped(const char *font_file, int tables, const struct webkit_choices *choices, const char *language,
                         UScriptCode script, int rtl, int kerning, const char *text, char *out, size_t out_size,
                         unsigned long calls[5]) {
    snprintf(out, out_size, "(shaping failed)");
    hb_variation_t variations[8];
    hb_feature_t features[8];
    int variation_count = parse_list(choices ? choices->variations : NULL, parse_variation, variations, sizeof variations[0], 8);
    int feature_count = parse_list(choices ? choices->features : NULL, parse_feature, features, sizeof features[0], 8);
    if (variation_count < 0 || feature_count < 0)
        return 0;
    size_t size;
    char *data = read_file(font_file, &size);
    if (!data)
        return 0;
    hb_blob_t *blob = hb_blob_create(data, (unsigned)size, HB_MEMORY_MODE_READONLY, data, free);
    struct webkit_font w;
    webkit_font_open(&w, blob, 0, tables, 16, variations, (unsigned)variation_count);
    w.features = features;
    w.feature_count = (unsigned)feature_count;
    w.color = choices ? choices->color : 0;
    hb_blob_destroy(blob);
    uint16_t units[256];
    int length = utf16_of(text, units, 256);
    hb_buffer_t *buffer = hb_buffer_create();
    int ok = webkit_shape(&w, buffer, units, length, 1, length - 2, language, script, rtl, kerning);
    if (ok)
        glyph_string(buffer, w.font, out, out_size);
    for (int i = 0; i < 5; i++)
        calls[i] += w.calls[i];
    hb_buffer_destroy(buffer);
    webkit_font_close(&w);
    return ok;
}

/* webkit_shaped, compared with EXPECTED. */
static int webkit_shapes_with(const char *font_file, int tables, const struct webkit_choices *choices, const char *language,
                              UScriptCode script, int rtl, int kerning, const char *text, const char *expected,
                              unsigned long calls[5]) {
    char out[4096];
    int same = webkit_shaped(font_file, tables, choices, language, script, rtl, kerning, text, out, sizeof out, calls) &&
               strcmp(out, expected) == 0;
    if (!same)
        printf("harfbuzz-test: WebKit's way (%s), %s \"%s\": %s\n", tables ? "tables" : "blob", font_file, text, out);
    return same;
}

static int webkit_shapes_to(const char *font_file, int tables, const char *language, UScriptCode script, int rtl, int kerning,
                            const char *text, const char *expected, unsigned long calls[5]) {
    return webkit_shapes_with(font_file, tables, NULL, language, script, rtl, kerning, text, expected, calls);
}

/* TEXT shaped with FONT_FILE at upem by HarfBuzz's own functions,
 * clusters counted in characters as hb-shape counts them, compared with
 * EXPECTED. TABLES: a face made table by table under a sub-font. */
static int own_shapes_to(const char *font_file, int tables, const char *feature_text, const char *text, const char *expected) {
    hb_face_t *face = hb_face_create_from_file_or_fail(font_file, 0);
    if (!face)
        return 0;
    hb_font_t *font;
    if (tables) {
        hb_face_t *table_face = hb_face_create_for_tables(table_of, face, face_destroy);
        hb_font_t *parent = hb_font_create(table_face);
        hb_face_destroy(table_face);
        font = hb_font_create_sub_font(parent);
        hb_font_destroy(parent);
    } else {
        font = hb_font_create(face);
        hb_face_destroy(face);
    }
    unsigned upem = hb_face_get_upem(hb_font_get_face(font));
    hb_font_set_scale(font, (int)upem, (int)upem);
    hb_feature_t feature;
    unsigned features_count = feature_text && hb_feature_from_string(feature_text, -1, &feature) ? 1 : 0;
    hb_buffer_t *buffer = hb_buffer_create();
    hb_buffer_add_utf8(buffer, text, -1, 0, -1);
    unsigned n;
    hb_glyph_info_t *info = hb_buffer_get_glyph_infos(buffer, &n);
    for (unsigned i = 0; i < n; i++)
        info[i].cluster = i;
    hb_buffer_guess_segment_properties(buffer);
    char out[4096] = "(shaping failed)";
    if (hb_shape_full(font, buffer, features_count ? &feature : NULL, features_count, NULL))
        glyph_string(buffer, font, out, sizeof out);
    int same = strcmp(out, expected) == 0;
    if (!same)
        printf("harfbuzz-test: %s (%s) \"%s\": %s\n", font_file, tables ? "tables" : "blob", text, out);
    hb_buffer_destroy(buffer);
    hb_font_destroy(font);
    return same;
}

/* What the shaping above cannot show, because HarfBuzz falls back by
 * itself: Skia's colour flag in WebKit's variation function, asked
 * directly; the natural direction of a script that has none; font sizes
 * at the ends of what a page can ask. */
static void webkit_edges(void) {
    size_t size = 0;
    char *data = read_file("DejaVuSans.ttf", &size);
    check(data != NULL);
    if (!data)
        return;
    hb_blob_t *blob = hb_blob_create(data, (unsigned)size, HB_MEMORY_MODE_READONLY, data, free);
    /* U+2764 has no variation sequence in DejaVu Sans: an emoji selector
     * finds the plain glyph only in a colour font, a text selector only
     * in a plain one. */
    hb_codepoint_t plain = 0;
    struct webkit_font w;
    for (int color = 0; color < 2; color++) {
        webkit_font_open(&w, blob, 0, 0, 16, NULL, 0);
        w.color = color;
        hb_codepoint_t emoji = 0, text = 0;
        int got_emoji = hb_font_get_variation_glyph(w.font, 0x2764, 0xFE0F, &emoji);
        int got_text = hb_font_get_variation_glyph(w.font, 0x2764, 0xFE0E, &text);
        check(hb_font_get_nominal_glyph(w.font, 0x2764, &plain) && plain != 0);
        check(color ? got_emoji && emoji == plain && !got_text : !got_emoji && got_text && text == plain);
        check(w.calls[1] == 2);
        webkit_font_close(&w);
    }
    /* Old Hungarian is written either way: its natural direction is
     * INVALID (as are Old Italic's, Runic's and Tifinagh's, hb-common.cc),
     * and HarfBuzz refuses to shape the run, leaving the buffer as it was
     * given, whole, its content still characters. hb_shape gives no
     * answer (it returns void), and WebKit's
     * collectComplexTextRunsForCharacters checks neither the direction
     * nor the content type after it, so it reads those characters as
     * glyphs: on the WebKit patch list (design section 9). */
    static const uint16_t old_hungarian[] = {'(', 0xD803, 0xDC80, 0xD803, 0xDC81, 0xD803, 0xDCC0, ')'};
    hb_buffer_t *buffer = hb_buffer_create();
    webkit_font_open(&w, blob, 0, 0, 16, NULL, 0);
    int ok = webkit_shape(&w, buffer, old_hungarian, 8, 1, 6, "hu", USCRIPT_OLD_HUNGARIAN, -1, 1);
    check(!ok && hb_buffer_get_direction(buffer) == HB_DIRECTION_INVALID &&
          hb_buffer_get_content_type(buffer) == HB_BUFFER_CONTENT_TYPE_UNICODE && hb_buffer_get_length(buffer) == 3 &&
          whole(buffer, 1, 7, 1) && hb_buffer_get_glyph_infos(buffer, NULL)[0].codepoint == 0x10C80);
    /* Given a direction (the run's), it shapes: notdef glyphs. */
    check(webkit_shape(&w, buffer, old_hungarian, 8, 1, 6, "hu", USCRIPT_OLD_HUNGARIAN, 1, 1) &&
          hb_buffer_get_content_type(buffer) == HB_BUFFER_CONTENT_TYPE_GLYPHS && hb_buffer_get_length(buffer) == 3 &&
          whole(buffer, 1, 7, 1));
    webkit_font_close(&w);
    hb_blob_destroy(blob);
    /* Font sizes 0, 0.01, 32767 and a million (positions past 16.16's
     * range clamp, as Skia's do): Arabic in a cursive Nastaliq font and
     * Latin with ligatures and kerning, on the bytes and table by table. */
    static const char *const size_fonts[] = {"fonts/NotoNastaliqUrdu-Regular.ttf", "DejaVuSans.ttf"};
    static const float sizes[] = {0, 0.01f, 32767, 1e6f};
    unsigned long glyphs = 0;
    for (int f = 0; f < 2; f++) {
        data = read_file(size_fonts[f], &size);
        check(data != NULL);
        if (!data)
            continue;
        blob = hb_blob_create(data, (unsigned)size, HB_MEMORY_MODE_READONLY, data, free);
        uint16_t units[64];
        int length = utf16_of(f ? "(office AVATAR)" : "(\xd9\x85\xd8\xb1\xd8\xad\xd8\xa8\xd8\xa7 \xd8\xa8\xd8\xa7\xd9\x84\xd8\xb9\xd8\xa7\xd9\x84\xd9\x85)", units, 64);
        for (int tables = 0; tables < 2; tables++)
            for (int i = 0; i < 4; i++) {
                webkit_font_open(&w, blob, 0, tables, sizes[i], NULL, 0);
                ok = webkit_shape(&w, buffer, units, length, 1, length - 2, f ? "en" : "ur",
                                  f ? USCRIPT_LATIN : USCRIPT_ARABIC, f ? 0 : 1, 1);
                check(ok && whole(buffer, 1, (unsigned)length - 1, 1));
                glyphs += hb_buffer_get_length(buffer);
                unsigned n = 0;
                hb_glyph_position_t *positions = hb_buffer_get_glyph_positions(buffer, &n);
                long long advance = 0;
                for (unsigned k = 0; k < n; k++)
                    advance += positions[k].x_advance;
                /* Nothing at size 0; something from 32767 up. */
                check(i == 0 ? advance == 0 : i == 1 || advance > 0);
                webkit_font_close(&w);
            }
        hb_blob_destroy(blob);
    }
    printf("harfbuzz-test: font sizes 0 to 1e6: %lu glyphs\n", glyphs);
    check(glyphs == 240);
    hb_buffer_destroy(buffer);
}

static void webkit_way(void) {
    /* HarfBuzz's own functions, at upem: the known answers are hb-shape's
     * of this release. */
    for (int tables = 0; tables < 2; tables++) {
        check(own_shapes_to("DejaVuSans.ttf", tables, NULL, "office fluffy",
                            "[o=0+1253|uniFB03=1+1980|c=4+1126|e=5+1260|space=6+651|fl=7+1290|u=9+1298|uniFB00=10+1411|y=12+1212]"));
        check(own_shapes_to("DejaVuSans.ttf", tables, "-liga", "office", "[o=0+1253|f=1+721|f=2+721|i=3+569|c=4+1126|e=5+1260]"));
        check(own_shapes_to("DejaVuSans.ttf", tables, NULL, "AVATAR", "[A=0+1270|V=1+1270|A=2+1242|T=3+1092|A=4+1401|R=5+1423]"));
        check(own_shapes_to("DejaVuSans.ttf", tables, "-kern", "AVATAR", "[A=0+1401|V=1+1401|A=2+1401|T=3+1251|A=4+1401|R=5+1423]"));
        check(own_shapes_to("DejaVuSans.ttf", tables, NULL, "שָׁלוֹם",
                            "[uni05DD=6+1359|uni05B9=4+0|uni05D5=4+558|uni05DC=3+1164|uni05B8=0+0|uni05C1=0+0|uni05E9=0+1451]"));
        check(own_shapes_to("DejaVuSans.ttf", tables, NULL, "مرحبا",
                            "[uniFE8E=4+624|uniFE92=3+618|uniFEA3=2+1266|uniFEAE=1+1130|uniFEE3=0+1097]"));
        check(own_shapes_to("NotoSansDevanagari-Regular.ttf", tables, NULL, "क्षत्रिय हिन्दी",
                            "[gid176=0+712|gid604=3+259|gid266=3+552|gid49=7+580|gid1=8+260|gid604=9+259|gid59=9+531|gid199=11+309|"
                            "gid40=13+520|gid650=13+259]"));
    }

    /* WebKit's: its functions on a sub-font at 16 px, UTF-16 with
     * context, cluster level CHARACTERS (clusters are UTF-16 indexes),
     * positions in 16.16; the face on the bytes, then table by table. */
    unsigned long calls[5] = {0};
    for (int tables = 0; tables < 2; tables++) {
        check(webkit_shapes_to("DejaVuSans.ttf", tables, "en", USCRIPT_LATIN, 0, 1, "(office fluffy)", "[o=1+655360|uniFB03=2+983040|c=5+589824|e=6+655360|space=7+327680|fl=8+655360|u=10+655360|" "uniFB00=11+720896|y=13+589824]", calls));
        check(webkit_shapes_to("DejaVuSans.ttf", tables, "en", USCRIPT_LATIN, 0, 1, "(AVATAR)", "[A=1+653824|V=2+653824|A=3+639488|T=4+573952|A=5+720896|R=6+720896]", calls));
        check(webkit_shapes_to("DejaVuSans.ttf", tables, "en", USCRIPT_LATIN, 0, 0, "(AVATAR)", "[A=1+720896|V=2+720896|A=3+720896|T=4+655360|A=5+720896|R=6+720896]", calls));
        check(webkit_shapes_to("DejaVuSans.ttf", tables, "he", USCRIPT_HEBREW, 1, 1, "(שָׁלוֹם)", "[uni05DD=7+720896|uni05B9=6+0|uni05D5=5+262144|uni05DC=4+589824|uni05B8=2+0|uni05C1=3+0|" "uni05E9=1+720896]", calls));
        check(webkit_shapes_to("DejaVuSans.ttf", tables, "ar", USCRIPT_ARABIC, 1, 1, "(مرحبا)", "[uniFE8E=5+327680|uniFE92=4+327680|uniFEA3=3+655360|uniFEAE=2+589824|uniFEE3=1+589824]", calls));
        check(webkit_shapes_to("NotoSansDevanagari-Regular.ttf", tables, "hi", USCRIPT_DEVANAGARI, 0, 1, "(क्षत्रिय हिन्दी)", "[gid176=1+720896|gid604=7+262144|gid266=4+589824|gid49=8+589824|gid1=9+262144|" "gid604=11+262144|gid59=10+524288|gid199=12+341836|gid40=14+524288|gid650=15+262144]",
                               calls));
        /* A variation selector (U+FE0F after U+2764, which DejaVu has
         * without one): WebKit's variation function; and a tab and a
         * soft hyphen, which WebKit draws as a space and a zero-width
         * space. */
        check(webkit_shapes_to("DejaVuSans.ttf", tables, "en", USCRIPT_COMMON, 0, 1, "(a\xe2\x9d\xa4\xef\xb8\x8f\tb\xc2\xad)", "[a=1+655360|uni2764=2+851968|space=3+0|space=4+327680|b=5+655360|space=6+0]",
                               calls));
        /* Marks a font without GPOS for them, placed by HarfBuzz's
         * fallback from WebKit's glyph extents. */
        check(webkit_shapes_to("fonts/8228d035fcd65d62ec9728fb34f42c63be93a5d3.ttf", tables, "en", USCRIPT_LATIN, 0, 1,
                               "(x\xcc\x81X\xcc\x81)", "[x=1+524288|acutecomb=2@-32768,65536+0|X=3+655360|acutecomb=4@-98304,262144+0]", calls));
        /* The natural writing direction: the script's own. */
        check(webkit_shapes_to("DejaVuSans.ttf", tables, "ar", USCRIPT_ARABIC, -1, 1, "(مرحبا)", "[uniFE8E=5+327680|uniFE92=4+327680|uniFEA3=3+655360|uniFEAE=2+589824|uniFEE3=1+589824]", calls));
        check(webkit_shapes_to("DejaVuSans.ttf", tables, "en", USCRIPT_LATIN, -1, 1, "(AVATAR)", "[A=1+653824|V=2+653824|A=3+639488|T=4+573952|A=5+720896|R=6+720896]", calls));
        /* CSS font features (FontPlatformData::features), with kerning
         * off and on. */
        static const struct webkit_choices no_ligatures = {NULL, "liga=0", 0};
        check(webkit_shapes_with("DejaVuSans.ttf", tables, &no_ligatures, "en", USCRIPT_LATIN, 0, 0, "(office AV)", "[o=1+655360|f=2+393216|f=3+393216|i=4+262144|c=5+589824|e=6+655360|space=7+327680|A=8+720896|"
                                 "V=9+720896]", calls));
        check(webkit_shapes_with("DejaVuSans.ttf", tables, &no_ligatures, "en", USCRIPT_LATIN, 0, 1, "(office AV)", "[o=1+655360|f=2+393216|f=3+393216|i=4+262144|c=5+589824|e=6+655360|space=7+327680|A=8+653824|"
                                 "V=9+720896]", calls));
        /* A variable font at a design position Skia gives, and at its
         * default. */
        static const struct webkit_choices heavy = {"wght=900", NULL, 0};
        check(webkit_shapes_with("fonts/NotoSans-VF.abc.ttf", tables, &heavy, "en", USCRIPT_LATIN, 0, 1, "(abcabc)", "[gid1=1+655360|gid2=2+655360|gid3=3+589824|gid1=4+655360|gid2=5+655360|gid3=6+589824]", calls));
        check(webkit_shapes_to("fonts/NotoSans-VF.abc.ttf", tables, "en", USCRIPT_LATIN, 0, 1, "(abcabc)", "[gid1=1+589824|gid2=2+655360|gid3=3+524288|gid1=4+589824|gid2=5+655360|gid3=6+524288]", calls));
        /* A text-style selector (U+FE0E) for a color font: WebKit
         * refuses the plain glyph. */
        static const struct webkit_choices color = {NULL, NULL, 1};
        check(webkit_shapes_with("DejaVuSans.ttf", tables, &color, "en", USCRIPT_COMMON, 0, 1, "(\xe2\x9d\xa4\xef\xb8\x8e\xe2\x9d\xa4\xef\xb8\x8f)", "[uni2764=1+851968|space=2+0|uni2764=3+851968]", calls));
        /* The order of WebKit's features: its kern=0 first, then the
         * font's, so a font feature kern=1 wins over kerning turned off
         * (the run comes out kerned). */
        static const struct webkit_choices kern_on = {NULL, "kern=1", 0};
        check(webkit_shapes_with("DejaVuSans.ttf", tables, &kern_on, "en", USCRIPT_LATIN, 0, 0, "(AVATAR)", "[A=1+653824|V=2+653824|A=3+639488|T=4+573952|A=5+720896|R=6+720896]", calls));
    }
    webkit_edges();
    char heavy_out[512], regular_out[512];
    static const struct webkit_choices heavy = {"wght=900", NULL, 0};
    check(webkit_shaped("fonts/NotoSans-VF.abc.ttf", 0, &heavy, "en", USCRIPT_LATIN, 0, 1, "(a)", heavy_out, sizeof heavy_out, calls) &&
          webkit_shaped("fonts/NotoSans-VF.abc.ttf", 0, NULL, "en", USCRIPT_LATIN, 0, 1, "(a)", regular_out, sizeof regular_out, calls) &&
          strcmp(heavy_out, regular_out) != 0);
    /* The natural directions WebKit asks of HarfBuzz. */
    check(hb_script_get_horizontal_direction(HB_SCRIPT_LATIN) == HB_DIRECTION_LTR &&
          hb_script_get_horizontal_direction(HB_SCRIPT_ARABIC) == HB_DIRECTION_RTL &&
          hb_script_get_horizontal_direction(HB_SCRIPT_HEBREW) == HB_DIRECTION_RTL &&
          hb_script_get_horizontal_direction(HB_SCRIPT_DEVANAGARI) == HB_DIRECTION_LTR &&
          hb_script_get_horizontal_direction(HB_SCRIPT_OLD_HUNGARIAN) == HB_DIRECTION_INVALID &&
          hb_script_get_horizontal_direction(HB_SCRIPT_INVALID) == HB_DIRECTION_LTR);
    printf("harfbuzz-test: WebKit's functions called: nominal %lu, variation %lu, advance %lu, advances %lu, extents %lu\n",
           calls[0], calls[1], calls[2], calls[3], calls[4]);
    check(calls[0] == 230 && calls[1] == 6 && calls[2] == 4 && calls[3] == 34 &&
          calls[4] == 8);
}

/* ---- 5. OpenType MATH, as WebCore's MathML asks ---- */

/* OpenTypeMathData::getMirroredGlyph (WPE builds it: OPENTYPE_MATH is
 * off there, HarfBuzz on): CODE_POINT shaped alone, right to left, no
 * script, with rtlm, on FONT; its glyph if it is one, else 0. */
static hb_codepoint_t mirrored_glyph(hb_font_t *font, hb_codepoint_t code_point) {
    if (!code_point)
        return 0;
    hb_buffer_t *buffer = hb_buffer_create();
    hb_buffer_set_direction(buffer, HB_DIRECTION_RTL);
    hb_buffer_set_content_type(buffer, HB_BUFFER_CONTENT_TYPE_UNICODE);
    hb_buffer_add(buffer, code_point, 0);
    static const hb_feature_t rtlm = {HB_TAG('r', 't', 'l', 'm'), 1, HB_FEATURE_GLOBAL_START, HB_FEATURE_GLOBAL_END};
    hb_shape(font, buffer, &rtlm, 1);
    unsigned count = 0;
    hb_glyph_info_t *info = hb_buffer_get_glyph_infos(buffer, &count);
    hb_codepoint_t glyph = count == 1 ? info[0].codepoint : 0;
    hb_buffer_destroy(buffer);
    return glyph;
}

/* OpenTypeMathData::getMathVariants (WPE builds its HarfBuzz form):
 * GLYPH's size variants and assembly parts, horizontal (LTR) or vertical
 * (BTT), asked PAGE (1 to 10; WebKit asks ten) at a time from offset 0,
 * the offset moved on by each answer's count while a page comes back
 * full, the assembly's italics correction not asked (NULL). The variant
 * glyphs and the parts go into VARIANTS and PARTS, up to MAX of each
 * (the rest only counted); their numbers into *VARIANT_COUNT and
 * *PART_COUNT. Gives 0 if either ran past 70000 pages (WebKit's loop
 * has no bound of its own; a table holds at most 65535 of each). */
static int webkit_math_variants(hb_font_t *font, hb_codepoint_t glyph, int vertical, unsigned page, hb_codepoint_t *variants,
                                hb_ot_math_glyph_part_t *parts, unsigned max, unsigned *variant_count, unsigned *part_count) {
    hb_direction_t direction = vertical ? HB_DIRECTION_BTT : HB_DIRECTION_LTR;
    hb_ot_math_glyph_variant_t variant_page[10];
    hb_ot_math_glyph_part_t part_page[10];
    unsigned count, offset = 0, pages = 0;
    *variant_count = *part_count = 0;
    if (page < 1 || page > 10)
        return 0;
    do {
        count = page;
        hb_ot_math_get_glyph_variants(font, glyph, direction, offset, &count, variant_page);
        offset += count;
        for (unsigned i = 0; i < count; i++, (*variant_count)++)
            if (*variant_count < max)
                variants[*variant_count] = variant_page[i].glyph;
        if (++pages > 70000)
            return 0;
    } while (count == page);
    offset = pages = 0;
    do {
        count = page;
        hb_ot_math_get_glyph_assembly(font, glyph, direction, offset, &count, part_page, NULL);
        offset += count;
        for (unsigned i = 0; i < count; i++, (*part_count)++)
            if (*part_count < max)
                parts[*part_count] = part_page[i];
        if (++pages > 70000)
            return 0;
    } while (count == page);
    return 1;
}

/* webkit_math_variants a page of PAGE at a time gives GLYPH's
 * VARIANT_COUNT variants and PART_COUNT parts, the same ones as one call
 * for all of them. */
static int math_pages_agree(hb_font_t *font, hb_codepoint_t glyph, int vertical, unsigned page, unsigned variant_count,
                            unsigned part_count) {
    hb_direction_t direction = vertical ? HB_DIRECTION_BTT : HB_DIRECTION_LTR;
    hb_codepoint_t variants[16];
    hb_ot_math_glyph_part_t parts[16];
    hb_ot_math_glyph_variant_t all_variants[16];
    hb_ot_math_glyph_part_t all_parts[16];
    unsigned got_variants, got_parts, all_variant_count = 16, all_part_count = 16;
    if (!webkit_math_variants(font, glyph, vertical, page, variants, parts, 16, &got_variants, &got_parts) ||
        got_variants != variant_count || got_parts != part_count ||
        hb_ot_math_get_glyph_variants(font, glyph, direction, 0, &all_variant_count, all_variants) != variant_count ||
        hb_ot_math_get_glyph_assembly(font, glyph, direction, 0, &all_part_count, all_parts, NULL) != part_count ||
        all_variant_count != variant_count || all_part_count != part_count)
        return 0;
    for (unsigned i = 0; i < variant_count; i++)
        if (variants[i] != all_variants[i].glyph)
            return 0;
    for (unsigned i = 0; i < part_count; i++)
        if (parts[i].glyph != all_parts[i].glyph || parts[i].flags != all_parts[i].flags ||
            parts[i].full_advance != all_parts[i].full_advance)
            return 0;
    return 1;
}

static void math(void) {
    hb_face_t *face = hb_face_create_from_file_or_fail("MathTestFontFull.otf", 0);
    check(face != NULL);
    if (!face)
        return;
    check(hb_ot_math_has_data(face));
    hb_font_t *font = hb_font_create(face);
    hb_font_set_scale(font, 2000, 1000);
    /* upstream's test/api/test-ot-math.c, its known answers */
    check(hb_ot_math_get_constant(font, HB_OT_MATH_CONSTANT_DELIMITED_SUB_FORMULA_MIN_HEIGHT) == 100);
    check(hb_ot_math_get_constant(font, HB_OT_MATH_CONSTANT_DISPLAY_OPERATOR_MIN_HEIGHT) == 200);
    check(hb_ot_math_get_constant(font, HB_OT_MATH_CONSTANT_MATH_LEADING) == 300);
    check(hb_ot_math_get_constant(font, HB_OT_MATH_CONSTANT_AXIS_HEIGHT) == 400);
    check(hb_ot_math_get_constant(font, HB_OT_MATH_CONSTANT_ACCENT_BASE_HEIGHT) == 500);
    check(hb_ot_math_get_constant(font, HB_OT_MATH_CONSTANT_SUBSCRIPT_SHIFT_DOWN) == 700);
    check(hb_ot_math_get_constant(font, HB_OT_MATH_CONSTANT_SPACE_AFTER_SCRIPT) == 3400);
    hb_codepoint_t glyph = 0, expect = 0;
    check(hb_font_get_glyph_from_name(font, "space", -1, &glyph) && hb_ot_math_get_glyph_italics_correction(font, glyph) == 0);
    check(hb_font_get_glyph_from_name(font, "A", -1, &glyph) && hb_ot_math_get_glyph_italics_correction(font, glyph) == 394);
    check(hb_font_get_glyph_from_name(font, "C", -1, &glyph) && hb_ot_math_get_glyph_italics_correction(font, glyph) == 904);
    /* Variants, as OpenTypeMathData::getMathVariants asks (ten at a
     * time; horizontal is LTR, vertical BTT). */
    hb_ot_math_glyph_variant_t variants[10];
    unsigned count = 10;
    check(hb_font_get_glyph_from_name(font, "arrowleft", -1, &glyph));
    check(hb_ot_math_get_glyph_variants(font, glyph, HB_DIRECTION_BTT, 0, NULL, NULL) == 0);
    check(hb_ot_math_get_glyph_variants(font, glyph, HB_DIRECTION_LTR, 0, &count, variants) == 3 && count == 3);
    check(hb_font_get_glyph_from_name(font, "uni2190_size2", -1, &expect) && variants[0].glyph == expect &&
          variants[0].advance == 4302);
    check(hb_font_get_glyph_from_name(font, "uni2190_size4", -1, &expect) && variants[2].glyph == expect &&
          variants[2].advance == 5802);
    check(hb_font_get_glyph_from_name(font, "arrowup", -1, &glyph));
    count = 10;
    check(hb_ot_math_get_glyph_variants(font, glyph, HB_DIRECTION_BTT, 0, &count, variants) == 4 && count == 4);
    check(hb_font_get_glyph_from_name(font, "uni2191_size5", -1, &expect) && variants[3].glyph == expect &&
          variants[3].advance == 3751);
    /* An assembly. */
    hb_ot_math_glyph_part_t parts[10];
    hb_position_t italics = -1;
    count = 10;
    check(hb_font_get_glyph_from_name(font, "arrowright", -1, &glyph));
    check(hb_ot_math_get_glyph_assembly(font, glyph, HB_DIRECTION_LTR, 0, &count, parts, &italics) == 3 && count == 3);
    check(hb_font_get_glyph_from_name(font, "left", -1, &expect) && parts[0].glyph == expect &&
          parts[0].start_connector_length == 800 && parts[0].end_connector_length == 384 && parts[0].full_advance == 2000 &&
          !(parts[0].flags & HB_OT_MATH_GLYPH_PART_FLAG_EXTENDER));
    check(hb_font_get_glyph_from_name(font, "horizontal", -1, &expect) && parts[1].glyph == expect &&
          (parts[1].flags & HB_OT_MATH_GLYPH_PART_FLAG_EXTENDER));
    /* An assembly's italics correction. */
    check(hb_font_get_glyph_from_name(font, "arrowleft", -1, &glyph));
    hb_ot_math_get_glyph_assembly(font, glyph, HB_DIRECTION_LTR, 0, NULL, NULL, &italics);
    check(italics == 248);
    check(hb_font_get_glyph_from_name(font, "arrowup", -1, &glyph));
    hb_ot_math_get_glyph_assembly(font, glyph, HB_DIRECTION_TTB, 0, NULL, NULL, &italics);
    check(italics == 662);
    /* WebKit's paging, ten at a time and in smaller pages (full pages,
     * then a short or empty one): the same variants and parts as one
     * call. Sideways, arrowleft has 3 variants and 1 part, arrowright 5
     * and 3; upright, arrowup 4 and 2, and uni21A7 5 and 13 (WebKit's
     * ten, then three). */
    static const char *const paged[] = {"arrowleft", "arrowup", "arrowright", "uni21A7"};
    static const unsigned paged_counts[4][2][2] = {
        {{3, 1}, {0, 0}}, {{0, 0}, {4, 2}}, {{5, 3}, {0, 0}}, {{0, 0}, {5, 13}}};
    for (int k = 0; k < 4; k++) {
        check(hb_font_get_glyph_from_name(font, paged[k], -1, &glyph));
        for (int vertical = 0; vertical < 2; vertical++)
            for (unsigned page = 1; page <= 10; page++)
                check(math_pages_agree(font, glyph, vertical, page, paged_counts[k][vertical][0], paged_counts[k][vertical][1]));
    }
    /* Glyphs past the font's: nothing. */
    unsigned glyph_count = hb_face_get_glyph_count(face), none_variants = 1, none_parts = 1;
    hb_codepoint_t none_glyph[1];
    hb_ot_math_glyph_part_t none_part[1];
    check(webkit_math_variants(font, glyph_count, 1, 10, none_glyph, none_part, 1, &none_variants, &none_parts) &&
          none_variants == 0 && none_parts == 0);
    check(webkit_math_variants(font, 0xFFFF, 0, 10, none_glyph, none_part, 1, &none_variants, &none_parts) &&
          none_variants == 0 && none_parts == 0);
    check(webkit_math_variants(font, 0x10005, 1, 10, none_glyph, none_part, 1, &none_variants, &none_parts) &&
          none_variants == 0 && none_parts == 0);
    hb_font_destroy(font);
    hb_face_destroy(face);
    /* Mirrored glyphs, of DejaVu Sans (which has a MATH table): HarfBuzz
     * mirrors by Unicode's pairs when shaping right to left; a
     * character with no mirror stays; nothing for 0. */
    face = hb_face_create_from_file_or_fail("DejaVuSans.ttf", 0);
    check(face != NULL);
    if (face) {
        font = hb_font_create(face);
        hb_codepoint_t paren = 0, element = 0, a = 0;
        check(hb_font_get_nominal_glyph(font, ')', &paren) && hb_font_get_nominal_glyph(font, 0x220B, &element) &&
              hb_font_get_nominal_glyph(font, 'A', &a));
        check(mirrored_glyph(font, '(') == paren && mirrored_glyph(font, 0x2208) == element && mirrored_glyph(font, 'A') == a &&
              mirrored_glyph(font, 0) == 0);
        hb_font_destroy(font);
        hb_face_destroy(face);
    }
    /* Noto Sans Devanagari has no MATH table: no data, and every answer
     * 0. */
    face = hb_face_create_from_file_or_fail("NotoSansDevanagari-Regular.ttf", 0);
    check(face && !hb_ot_math_has_data(face));
    if (face) {
        font = hb_font_create(face);
        check(hb_ot_math_get_constant(font, HB_OT_MATH_CONSTANT_AXIS_HEIGHT) == 0);
        check(hb_ot_math_get_glyph_variants(font, 36, HB_DIRECTION_BTT, 0, NULL, NULL) == 0);
        hb_font_destroy(font);
        hb_face_destroy(face);
    }
}

/* ---- 6. hostile input ---- */

/* Each section that draws numbers seeds its own sequence, so a change in
 * one section leaves the others' pinned counts as they are. */
static uint64_t rng_state;
static void rng_seed(uint64_t seed) {
    rng_state = seed;
}
static uint32_t rng(void) {
    rng_state ^= rng_state << 13;
    rng_state ^= rng_state >> 7;
    rng_state ^= rng_state << 17;
    return (uint32_t)(rng_state >> 16);
}

static uint32_t be32(const unsigned char *p) {
    return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3];
}

/* The bytes of table TAG in the font, or of its table directory for
 * TAG 0; gives 0 if the font has no such table inside it. */
static int table_range(const unsigned char *font, size_t size, uint32_t tag, size_t *start, size_t *length) {
    if (size < 12)
        return 0;
    unsigned tables = (unsigned)font[4] << 8 | font[5];
    if (12 + 16 * (size_t)tables > size)
        return 0;
    if (!tag) {
        *start = 0;
        *length = 12 + 16 * (size_t)tables;
        return 1;
    }
    for (unsigned i = 0; i < tables; i++) {
        const unsigned char *record = font + 12 + 16 * i;
        uint32_t offset = be32(record + 8), len = be32(record + 12);
        if (be32(record) == tag && len && offset <= size && len <= size - offset) {
            *start = offset;
            *length = len;
            return 1;
        }
    }
    return 0;
}

/* Changes N places in BYTES[START..START+LENGTH): a random byte, an
 * offset-like 16-bit value (0, 1, 0x7FFF, 0x8000, 0xFFFF), 0xFF, or one
 * more. */
static void mutate(unsigned char *bytes, size_t start, size_t length, int n) {
    static const uint16_t edges[] = {0x0000, 0x0001, 0x7FFF, 0x8000, 0xFFFF};
    for (int k = 0; k < n && length; k++) {
        size_t at = start + rng() % length;
        switch (rng() % 4) {
        case 0:
            bytes[at] = (unsigned char)rng();
            break;
        case 1:
            if (at + 1 < start + length) {
                uint16_t v = edges[rng() % 5];
                bytes[at] = (unsigned char)(v >> 8);
                bytes[at + 1] = (unsigned char)v;
            }
            break;
        case 2:
            bytes[at] = 0xFF;
            break;
        default:
            bytes[at]++;
            break;
        }
    }
}

static unsigned long hostile_shapes, hostile_failed, hostile_broken;
static uint64_t hostile_glyphs;

/* Random coordinates for every axis of FACE's fvar (up to MAX) into
 * VARIATIONS, as a page's font-variation-settings may set them, at
 * times outside the axis; gives their number. */
static unsigned random_variations(hb_face_t *face, hb_variation_t *variations, unsigned max) {
    hb_ot_var_axis_info_t axes[8];
    unsigned count = max < 8 ? max : 8;
    if (!hb_ot_var_has_data(face))
        return 0;
    hb_ot_var_get_axis_infos(face, 0, &count, axes);
    for (unsigned i = 0; i < count; i++) {
        float low = axes[i].min_value, high = axes[i].max_value;
        variations[i].tag = axes[i].tag;
        switch (rng() % 4) {
        case 0:
            variations[i].value = low;
            break;
        case 1:
            variations[i].value = high;
            break;
        case 2:
            variations[i].value = high + 1000;
            break;
        default:
            variations[i].value = low + (high - low) * (float)(rng() % 1001) / 1000;
            break;
        }
    }
    return count;
}

static uint64_t math_sum;

static void math_add(int64_t value) {
    math_sum = (math_sum ^ (uint64_t)value) * 0x100000001b3ull;
}

/* Everything OpenTypeMathData asks of a font's MATH table, for the first
 * 48 glyphs of FONT and three past its last (its glyph count, 0xFFFF,
 * 0x10005), summed into math_sum - the variants and assemblies paged as
 * getMathVariants pages them; and getMirroredGlyph. Gives 0 if paging
 * ran away. */
static int math_probe(hb_font_t *font) {
    hb_face_t *face = hb_font_get_face(font);
    math_add(hb_ot_math_has_data(face));
    for (int c = 0; c <= HB_OT_MATH_CONSTANT_RADICAL_DEGREE_BOTTOM_RAISE_PERCENT; c++)
        math_add(hb_ot_math_get_constant(font, (hb_ot_math_constant_t)c));
    math_add(hb_ot_math_get_min_connector_overlap(font, HB_DIRECTION_LTR));
    math_add(hb_ot_math_get_min_connector_overlap(font, HB_DIRECTION_BTT));
    unsigned glyphs = hb_face_get_glyph_count(face);
    int ok = 1;
    for (hb_codepoint_t n = 0; n < 51; n++) {
        hb_codepoint_t g = n < 48 ? n : n == 48 ? glyphs : n == 49 ? 0xFFFF : 0x10005;
        if (n < 48 && g >= glyphs)
            continue;
        math_add(hb_ot_math_get_glyph_italics_correction(font, g));
        math_add(hb_ot_math_get_glyph_top_accent_attachment(font, g));
        math_add(hb_ot_math_is_glyph_extended_shape(face, g));
        for (int k = 0; k < 4; k++)
            math_add(hb_ot_math_get_glyph_kerning(font, g, (hb_ot_math_kern_t)k, (hb_position_t)(rng() % 4000) - 1000));
        for (int vertical = 0; vertical < 2; vertical++) {
            hb_codepoint_t variants[64];
            hb_ot_math_glyph_part_t parts[64];
            unsigned variant_count, part_count;
            ok &= webkit_math_variants(font, g, vertical, 10, variants, parts, 64, &variant_count, &part_count);
            math_add(variant_count);
            math_add(part_count);
            for (unsigned i = 0; i < variant_count && i < 64; i++)
                math_add(variants[i]);
            for (unsigned i = 0; i < part_count && i < 64; i++)
                math_add((int64_t)parts[i].glyph << 32 ^ parts[i].full_advance ^
                         (int64_t)(parts[i].flags & HB_OT_MATH_GLYPH_PART_FLAG_EXTENDER) << 48);
            hb_position_t italics = 0;
            hb_ot_math_get_glyph_assembly(font, g, vertical ? HB_DIRECTION_BTT : HB_DIRECTION_LTR, 0, NULL, NULL, &italics);
            math_add(italics);
        }
    }
    static const hb_codepoint_t mirrors[] = {'(', '[', '{', '<', 0x2208, 0x221A, 0x2211, 0x27E8};
    for (size_t i = 0; i < sizeof mirrors / sizeof mirrors[0]; i++)
        math_add(mirrored_glyph(font, mirrors[i]));
    return ok;
}

/* One shape, counted: OK it succeeded, then whether it is whole. */
static void count_shape(int ok, hb_buffer_t *buffer, unsigned start, unsigned end, int monotone) {
    hostile_shapes++;
    if (!ok)
        hostile_failed++;
    else if (!whole(buffer, start, end, monotone))
        hostile_broken++;
    else
        hostile_glyphs += hb_buffer_get_length(buffer);
}

static unsigned long math_runaway;

/* The changed font in BLOB (FACE on it) shaped with the texts, WebKit's
 * way and by HarfBuzz's own functions at upem, a variable font at random
 * coordinates; then its MATH table probed. WebKit's way varies as pages
 * do: the face on the bytes or table by table (ROUND's parity), a font
 * size among the ordinary and the extreme, each text under its own
 * script or another, kerning on or off, and the font's CSS features
 * from a list of edge values and unknown tags. */
static void shape_hostile_font(hb_blob_t *blob, hb_face_t *face, const char *const *texts, const UScriptCode *text_scripts,
                               int text_count, int round) {
    static const float sizes[] = {16, 16, 13.5f, 0, 0.01f, 32767, 1e6f};
    static const UScriptCode other_scripts[] = {USCRIPT_COMMON, USCRIPT_LATIN, USCRIPT_ARABIC, USCRIPT_DEVANAGARI,
                                                USCRIPT_HEBREW, USCRIPT_THAI, USCRIPT_HAN, USCRIPT_INHERITED};
    static const char *const feature_sets[] = {NULL, "aalt=3", "salt=65535", "swsh=2147483647", "cv01=7", "zq9x=1,kern=1",
                                               "liga=0,clig=0,dlig", "smcp,c2sc,onum,tnum"};
    hb_buffer_t *buffer = hb_buffer_create();
    struct webkit_font w;
    hb_variation_t variations[8];
    hb_feature_t features[8];
    unsigned variation_count = random_variations(face, variations, 8);
    webkit_font_open(&w, blob, 0, round % 2, sizes[rng() % (sizeof sizes / sizeof sizes[0])], variations, variation_count);
    int feature_count = parse_list(feature_sets[rng() % (sizeof feature_sets / sizeof feature_sets[0])], parse_feature, features,
                                   sizeof features[0], 8);
    w.features = features;
    w.feature_count = feature_count > 0 ? (unsigned)feature_count : 0;
    hb_font_t *own = hb_font_create(face);
    hb_font_set_variations(own, variations, variation_count);
    for (int t = 0; t < text_count; t++) {
        if (t) { /* WebKit's one font, scaled again for each size it shapes at */
            w.size = sizes[rng() % (sizeof sizes / sizeof sizes[0])];
            hb_font_set_scale(w.font, to_harfbuzz(w.size), to_harfbuzz(w.size));
            hb_font_set_ptem(w.font, w.size);
        }
        uint16_t units[512];
        int length = utf16_of(texts[t], units, 512);
        UScriptCode script =
            rng() % 2 ? text_scripts[t] : other_scripts[rng() % (sizeof other_scripts / sizeof other_scripts[0])];
        int ok = webkit_shape(&w, buffer, units, length, 1, length - 2, "en", script, t == 1 || t == 2, (int)(rng() % 2));
        count_shape(ok, buffer, 1, (unsigned)length - 1, 0);
        hb_buffer_reset(buffer);
        hb_buffer_add_utf8(buffer, texts[t], -1, 0, -1);
        hb_buffer_guess_segment_properties(buffer);
        ok = hb_shape_full(own, buffer, NULL, 0, NULL) && hb_buffer_allocation_successful(buffer);
        count_shape(ok, buffer, 0, (unsigned)strlen(texts[t]), 1);
    }
    /* MathML's questions, of a plain font on WebKit's face, as
     * createOpenTypeMathHarfBuzzFont makes it (on the bytes or table by
     * table). */
    hb_font_t *plain = hb_font_create(hb_font_get_face(w.font));
    if (!math_probe(plain))
        math_runaway++;
    hb_font_destroy(plain);
    hb_font_destroy(own);
    webkit_font_close(&w);
    hb_buffer_destroy(buffer);
}

static void hostile_fonts(void) {
    rng_seed(0x2545f4914f6cdd1dull);
    /* TrueType with GSUB/GPOS/GDEF (DejaVu Sans, Noto Sans Devanagari,
     * Noto Nastaliq Urdu: cursive chains), a variable TrueType font
     * (gvar, HVAR, MVAR, avar), a variable CFF2 font (BASE, VORG, VVAR),
     * AAT fonts (morx; kerx with ankr; trak), a font with a kern table,
     * a color font (COLR, CPAL) and a MATH font. */
    static const char *const fonts[] = {
        "DejaVuSans.ttf",
        "NotoSansDevanagari-Regular.ttf",
        "fonts/NotoNastaliqUrdu-Regular.ttf",
        "fonts/NotoSans-VF.abc.ttf",
        "fonts/NotoSansCJK-VF.abc.otf",
        "fonts/MORXTwentyeight.ttf",
        "fonts/76945ad2b2303cbdf235f5be45285993eb65694b.ttf",
        "fonts/TRAK.ttf",
        "fonts/e39391c77a6321c2ac7a2d644de0396470cd4bfe.ttf",
        "fonts/53374c7ca3657be37efde7ed02ae34229a56ae1f.ttf",
        "MathTestFontFull.otf",
    };
    static const char *const texts[] = {"(office AVATAR fi)", "(שָׁלוֹם עולם)", "(مرحبا بالعالم)", "(क्षत्रिय हिन्दी र्क)",
                                        "(AxEyDyy abc)"};
    static const UScriptCode text_scripts[] = {USCRIPT_LATIN, USCRIPT_HEBREW, USCRIPT_ARABIC, USCRIPT_DEVANAGARI,
                                               USCRIPT_LATIN};
    /* The table directory, then tables; the last target cuts the font
     * short. */
    static const uint32_t targets[] = {
        0,
        HB_TAG('G', 'S', 'U', 'B'), HB_TAG('G', 'P', 'O', 'S'), HB_TAG('G', 'D', 'E', 'F'), HB_TAG('c', 'm', 'a', 'p'),
        HB_TAG('m', 'o', 'r', 'x'), HB_TAG('k', 'e', 'r', 'x'), HB_TAG('a', 'n', 'k', 'r'), HB_TAG('t', 'r', 'a', 'k'),
        HB_TAG('k', 'e', 'r', 'n'), HB_TAG('M', 'A', 'T', 'H'), HB_TAG('f', 'v', 'a', 'r'), HB_TAG('a', 'v', 'a', 'r'),
        HB_TAG('g', 'v', 'a', 'r'), HB_TAG('H', 'V', 'A', 'R'), HB_TAG('g', 'l', 'y', 'f'), HB_TAG('h', 'h', 'e', 'a'),
        HB_TAG('O', 'S', '/', '2'), HB_TAG('h', 'e', 'a', 'd'), HB_TAG('m', 'a', 'x', 'p'),
    };
    enum { TARGETS = sizeof targets / sizeof targets[0] + 1, ROUNDS = TARGETS * 6 };
    unsigned long aimed = 0;
    for (size_t f = 0; f < sizeof fonts / sizeof fonts[0]; f++) {
        size_t size = 0;
        unsigned char *original = (unsigned char *)read_file(fonts[f], &size);
        check(original != NULL && size > 1000);
        if (!original || size <= 1000) {
            printf("harfbuzz-test: cannot read %s\n", fonts[f]);
            free(original);
            continue;
        }
        for (int round = 0; round < ROUNDS; round++) {
            unsigned char *copy = malloc(size);
            if (!copy)
                break;
            memcpy(copy, original, size);
            size_t length = size, start, region;
            int target = round % TARGETS;
            if (target == TARGETS - 1) {
                length = 12 + rng() % (size - 12); /* cut short */
            } else if (table_range(copy, size, targets[target], &start, &region)) {
                mutate(copy, start, region, 1 + (int)(rng() % 48));
                aimed++;
            } else {
                mutate(copy, 0, size, 1 + (int)(rng() % 48)); /* no such table: anywhere */
            }
            hb_blob_t *blob = hb_blob_create((const char *)copy, (unsigned)length, HB_MEMORY_MODE_READONLY, copy, free);
            hb_face_t *face = hb_face_create(blob, 0);
            shape_hostile_font(blob, face, texts, text_scripts, (int)(sizeof texts / sizeof texts[0]), round);
            hb_face_destroy(face);
            hb_blob_destroy(blob);
        }
        free(original);
    }
    printf("harfbuzz-test: changed fonts: %lu shapes (%llu glyphs), %lu failed, %lu broken; %lu changes aimed at a table; "
           "MATH sum %016llx, %lu runaway\n",
           hostile_shapes, (unsigned long long)hostile_glyphs, hostile_failed, hostile_broken, aimed,
           (unsigned long long)math_sum, math_runaway);
    check(hostile_shapes == 11 * ROUNDS * 5 * 2 && hostile_failed == 0 && hostile_broken == 0 && math_runaway == 0);
    check(aimed == 666 && hostile_glyphs == 210027 && math_sum == 0x6f72e84eb66654d4ull);
}

/* A random UTF-16 unit, drawn from pools of every kind a page can
 * hold. */
static uint16_t random_unit(void) {
    static const uint16_t singles[] = {0x0000, 0x0009, 0x000A, 0x000D, 0x001B, 0x007F, 0x0085, 0x00A0, 0x00AD, 0x034F,
                                       0x061C, 0x0640, 0x180E, 0x200B, 0x200C, 0x200D, 0x200E, 0x200F, 0x2028, 0x2029,
                                       0x202A, 0x202E, 0x2060, 0x2066, 0x2069, 0x25CC, 0xFEFF, 0xFFFC, 0xFFFD, 0xFFFE,
                                       0xFFFF, 0xFE0E, 0xFE0F, 0x094D, 0x093C, 0x0E33, 0x0F7F, 0x1B44, 0xA9C0, 0x11A7};
    static const uint16_t ranges[][2] = {
        {0x0020, 0x007E}, {0x00C0, 0x024F}, {0x0300, 0x036F}, {0x0590, 0x05FF}, {0x0600, 0x06FF}, {0x0750, 0x077F},
        {0x0900, 0x097F}, {0x0980, 0x09FF}, {0x0A00, 0x0A7F}, {0x0B80, 0x0BFF}, {0x0D00, 0x0D7F}, {0x0D80, 0x0DFF},
        {0x0E00, 0x0E7F}, {0x0F00, 0x0FFF}, {0x1000, 0x109F}, {0x1100, 0x11FF}, {0x1780, 0x17FF}, {0x1800, 0x18AF},
        {0x1A00, 0x1AFF}, {0x1B00, 0x1B7F}, {0x1DC0, 0x1DFF}, {0x20D0, 0x20FF}, {0x3000, 0x303F}, {0x3130, 0x318F},
        {0x4E00, 0x4E7F}, {0xA980, 0xA9DF}, {0xAC00, 0xAC7F}, {0xFB00, 0xFB4F}, {0xFE00, 0xFE0F}, {0xFE20, 0xFE2F},
        {0xD800, 0xDBFF}, {0xDC00, 0xDFFF}, /* surrogates, paired or not */
    };
    if (rng() % 100 < 15)
        return singles[rng() % (sizeof singles / sizeof singles[0])];
    const uint16_t *range = ranges[rng() % (sizeof ranges / sizeof ranges[0])];
    return (uint16_t)(range[0] + rng() % (unsigned)(range[1] - range[0] + 1));
}

static void hostile_strings(void) {
    rng_seed(0x9e3779b97f4a7c15ull);
    static const char *const fonts[] = {"DejaVuSans.ttf", "NotoSansDevanagari-Regular.ttf", "fonts/NotoNastaliqUrdu-Regular.ttf",
                                        "fonts/NotoSans-VF.abc.ttf"};
    static const UScriptCode scripts[] = {USCRIPT_COMMON,  USCRIPT_LATIN,     USCRIPT_HEBREW,   USCRIPT_ARABIC,  USCRIPT_DEVANAGARI,
                                          USCRIPT_BENGALI, USCRIPT_THAI,      USCRIPT_TIBETAN,  USCRIPT_MYANMAR, USCRIPT_KHMER,
                                          USCRIPT_HANGUL,  USCRIPT_MONGOLIAN, USCRIPT_JAVANESE, USCRIPT_SINHALA, USCRIPT_INHERITED,
                                          USCRIPT_UNKNOWN, USCRIPT_OLD_HUNGARIAN, USCRIPT_OLD_ITALIC, USCRIPT_RUNIC,
                                          USCRIPT_TIFINAGH};
    static const char *const languages[] = {"en", "ar", "hi", "fa", "ur", "sr", "x-hbsc-1d", "zh-Hant", "", "und-Zzzz"};
    static const char *const feature_sets[] = {"", "liga=0", "smcp,c2sc", "aalt=3", "calt[2:5]=0,ss01", "-kern,+dlig[3:]",
                                               "init=0,medi=0,fina=0", "rvrn,mark=0,mkmk=0"};
    unsigned long shapes = 0, broken = 0, failed = 0, refused = 0;
    uint64_t glyphs = 0;
    hb_buffer_t *buffer = hb_buffer_create();
    for (size_t f = 0; f < sizeof fonts / sizeof fonts[0]; f++) {
        size_t size;
        char *data = read_file(fonts[f], &size);
        check(data != NULL);
        if (!data)
            continue;
        hb_blob_t *blob = hb_blob_create(data, (unsigned)size, HB_MEMORY_MODE_READONLY, data, free);
        struct webkit_font w;
        webkit_font_open(&w, blob, 0, 0, 13.5f, NULL, 0);
        hb_face_t *face = hb_face_create(blob, 0);
        hb_font_t *own = hb_font_create(face);
        hb_face_destroy(face);
        hb_blob_destroy(blob);
        for (int round = 0; round < 300; round++) {
            static uint16_t units[1200];
            int length = 1 + (int)(rng() % 1200);
            for (int i = 0; i < length; i++)
                units[i] = random_unit();
            unsigned start = rng() % (unsigned)length;
            int count = (int)(rng() % ((unsigned)length - start + 1));
            UScriptCode script = scripts[rng() % (sizeof scripts / sizeof scripts[0])];
            const char *language = languages[rng() % 10];
            /* The run's direction, or the script's own (none for the
             * Old Hungarian, Old Italic, Runic and Tifinagh scripts:
             * HarfBuzz refuses the run and leaves the buffer as it was
             * given). */
            int rtl = (int)(rng() % 3) - 1, kerning = (int)(rng() % 2);
            int ok = webkit_shape(&w, buffer, units, length, start, count, language, script, rtl, kerning);
            shapes++;
            if (!ok && rtl < 0 && hb_buffer_get_direction(buffer) == HB_DIRECTION_INVALID &&
                hb_buffer_get_content_type(buffer) == HB_BUFFER_CONTENT_TYPE_UNICODE &&
                whole(buffer, start, start + (unsigned)count, 1))
                refused++;
            else if (!ok)
                failed++;
            else if (!whole(buffer, start, start + (unsigned)count, 0))
                broken++;
            else
                glyphs += hb_buffer_get_length(buffer);
            /* HarfBuzz's own functions: any cluster level, features,
             * direction (vertical too), the script guessed. */
            hb_feature_t features[8];
            unsigned features_count = 0;
            char set[64];
            snprintf(set, sizeof set, "%s", feature_sets[rng() % 8]);
            for (char *p = set, *end; p && *p; p = end ? end + 1 : NULL) {
                end = strchr(p, ',');
                if (features_count < 8 && hb_feature_from_string(p, end ? (int)(end - p) : -1, &features[features_count]))
                    features_count++;
            }
            hb_buffer_reset(buffer);
            int level = (int)(rng() % 4);
            hb_buffer_set_cluster_level(buffer, (hb_buffer_cluster_level_t)level);
            hb_buffer_set_flags(buffer, rng() % 2 ? (hb_buffer_flags_t)(HB_BUFFER_FLAG_BOT | HB_BUFFER_FLAG_EOT)
                                                  : HB_BUFFER_FLAG_REMOVE_DEFAULT_IGNORABLES);
            hb_buffer_set_direction(buffer, (hb_direction_t)(HB_DIRECTION_LTR + rng() % 4));
            hb_buffer_add_utf16(buffer, units, length, start, count);
            hb_buffer_guess_segment_properties(buffer);
            ok = hb_shape_full(own, buffer, features, features_count, NULL) && hb_buffer_allocation_successful(buffer);
            shapes++;
            if (!ok)
                failed++;
            else if (!whole(buffer, start, start + (unsigned)count, level < 2))
                broken++;
            else
                glyphs += hb_buffer_get_length(buffer);
        }
        hb_font_destroy(own);
        webkit_font_close(&w);
    }
    printf("harfbuzz-test: random UTF-16: %lu shapes (%llu glyphs), %lu refused (no direction), %lu failed, %lu broken\n",
           shapes, (unsigned long long)glyphs, refused, failed, broken);
    check(shapes == 4 * 300 * 2 && failed == 0 && broken == 0);
    check(refused == 84);
    check(glyphs == 331513);

    /* Storms: a base and 20 000 marks; a Devanagari consonant and 10 000
     * virama-consonant pairs; 10 000 emoji joined by ZWJs. */
    hb_face_t *devanagari = hb_face_create_from_file_or_fail("NotoSansDevanagari-Regular.ttf", 0);
    hb_face_t *dejavu = hb_face_create_from_file_or_fail("DejaVuSans.ttf", 0);
    check(devanagari != NULL && dejavu != NULL);
    if (devanagari && dejavu) {
        static uint16_t storm[30002];
        hb_font_t *storm_fonts[2] = {hb_font_create(dejavu), hb_font_create(devanagari)};
        unsigned got[3][2];
        for (int kind = 0; kind < 3; kind++) {
            int length;
            if (kind == 0) {
                storm[0] = 'a';
                for (length = 1; length <= 20000; length++)
                    storm[length] = (uint16_t)(0x0300 + length % 0x70);
            } else if (kind == 1) {
                storm[0] = 0x0915;
                for (length = 1; length < 20001; length += 2) {
                    storm[length] = 0x094D;
                    storm[length + 1] = 0x0937;
                }
            } else {
                for (length = 0; length < 30000; length += 3) {
                    storm[length] = 0xD83D;
                    storm[length + 1] = 0xDC69;
                    storm[length + 2] = 0x200D;
                }
            }
            for (int which = 0; which < 2; which++) {
                hb_buffer_reset(buffer);
                hb_buffer_add_utf16(buffer, storm, length, 0, length);
                hb_buffer_guess_segment_properties(buffer);
                int ok = hb_shape_full(storm_fonts[which], buffer, NULL, 0, NULL) && hb_buffer_allocation_successful(buffer);
                check(ok && whole(buffer, 0, (unsigned)length, 1));
                got[kind][which] = hb_buffer_get_length(buffer);
            }
        }
        printf("harfbuzz-test: storms: %u %u, %u %u, %u %u glyphs\n", got[0][0], got[0][1], got[1][0], got[1][1], got[2][0],
               got[2][1]);
        check(got[0][0] == 20178 && got[0][1] == 20001 && got[1][0] == 20001 && got[1][1] == 10312 && got[2][0] == 20000 &&
          got[2][1] == 20000);
        hb_font_destroy(storm_fonts[0]);
        hb_font_destroy(storm_fonts[1]);
    }
    hb_face_destroy(devanagari);
    hb_face_destroy(dejavu);
    hb_buffer_destroy(buffer);
}

static int fuzz_malformed;

static uint32_t le32(const unsigned char *p) {
    return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

/* Upstream's _fuzzing_apply_extended_shape_ops (hb-shape-input.hh): the
 * operations after a font in the corpus's extended form - text added
 * and deleted (the first 16 characters kept in TEXT32), axes set (on
 * FONT), the subsetter's operations read and passed over; gives 0 for
 * operations upstream finds malformed. */
static int extended_ops(hb_face_t *face, hb_font_t *font, const unsigned char *p, const unsigned char *end, uint32_t text32[16]) {
    uint32_t text[4096];
    unsigned text_length = 0, axis_count = hb_ot_var_get_axis_count(face);
    hb_ot_var_axis_info_t axes[64];
    hb_variation_t variations[64];
    unsigned variations_count = 0;
    if (axis_count > 64)
        return 0; /* more than this harness holds: none in the corpus */
    if (axis_count)
        hb_ot_var_get_axis_infos(face, 0, &axis_count, axes);
    while (p < end) {
        unsigned op = *p++;
        uint32_t count;
        switch (op) {
        case 7: /* text added */
        case 8: /* text deleted */
            if (end - p < 4)
                return 0;
            count = le32(p);
            p += 4;
            for (uint32_t i = 0; i < count; i++, p += 4) {
                if (end - p < 4)
                    return 0;
                uint32_t cp = le32(p);
                if (op == 7) {
                    if (text_length == 4096)
                        return 0; /* more than this harness holds: none in the corpus */
                    text[text_length++] = cp;
                } else {
                    unsigned kept = 0;
                    for (unsigned k = 0; k < text_length; k++)
                        if (text[k] != cp)
                            text[kept++] = text[k];
                    text_length = kept;
                }
            }
            break;
        case 9: /* every axis at its default */
            variations_count = 0;
            break;
        case 10: /* axes set */
            if (end - p < 4)
                return 0;
            count = le32(p);
            p += 4;
            for (uint32_t i = 0; i < count; i++) {
                if (end - p < 17)
                    return 0;
                uint32_t tag = le32(p), bits[3];
                unsigned mode = p[4];
                float minimum, middle, maximum;
                for (int k = 0; k < 3; k++)
                    bits[k] = le32(p + 5 + 4 * k);
                memcpy(&minimum, &bits[0], 4);
                memcpy(&middle, &bits[1], 4);
                memcpy(&maximum, &bits[2], 4);
                p += 17;
                for (unsigned a = 0; a < axis_count; a++) {
                    if (axes[a].tag != tag)
                        continue;
                    float value = axes[a].default_value;
                    if (mode == 1)
                        value = !isnan(middle) ? middle : !isnan(minimum) ? minimum : !isnan(maximum) ? maximum : value;
                    else if (mode != 0)
                        return 0;
                    unsigned v = 0;
                    while (v < variations_count && variations[v].tag != tag)
                        v++;
                    if (v == variations_count) {
                        if (variations_count == 64)
                            return 0;
                        variations[variations_count++].tag = tag;
                    }
                    variations[v].value = value;
                    break;
                }
            }
            break;
        case 1: /* the subsetter's flags */
            if (end - p < 4)
                return 0;
            p += 4;
            break;
        case 2:
            break;
        case 3:
        case 4:
            if (end - p < 1)
                return 0;
            p++;
            break;
        case 5:
        case 6: /* a set's ranges */
            if (end - p < 5)
                return 0;
            count = le32(p + 1);
            p += 5;
            if ((uint64_t)(end - p) < (uint64_t)count * 8)
                return 0;
            p += (size_t)count * 8;
            break;
        default:
            return 0;
        }
    }
    hb_font_set_variations(font, variations_count ? variations : NULL, variations_count);
    for (unsigned i = 0; i < 16 && i < text_length; i++)
        text32[i] = text[i];
    return 1;
}

/* Upstream's hb-shape-fuzzer (test/fuzzing/hb-shape-fuzzer.cc,
 * hb-shape-input.hh) on one corpus file: the file as a font at scale
 * 12, its last bytes the variation coordinates and the text (or, in the
 * extended form, a font and then operations), shaped, then test_font;
 * and WebKit's way on the same bytes, both faces. Gives the glyphs, or
 * -1 if a shape failed (but the first, which verification may refuse)
 * or a buffer was not whole. */
static long fuzz_one(const unsigned char *data, size_t size) {
    static const unsigned char magic[8] = {'H', 'B', 'S', 'U', 'B', 'F', 'Z', '2'};
    size_t font_length = size;
    const unsigned char *ops = NULL;
    size_t ops_length = 0;
    if (size >= sizeof magic + 4 && memcmp(data + size - sizeof magic, magic, sizeof magic) == 0) {
        size_t at = size - sizeof magic - 4;
        uint32_t n = le32(data + at);
        if (n <= at) {
            font_length = at - n;
            ops = data + font_length;
            ops_length = n;
        }
    }
    hb_blob_t *blob = hb_blob_create((const char *)data, (unsigned)font_length, HB_MEMORY_MODE_READONLY, NULL, NULL);
    hb_face_t *face = hb_face_create(blob, 0);
    hb_font_t *font = hb_font_create(face);
    hb_font_set_scale(font, 12, 12);
    uint32_t text32[16] = {0};
    int malformed = 0;
    if (ops) {
        malformed = !extended_ops(face, font, ops, ops + ops_length, text32);
    } else {
        unsigned coords_count = size ? data[size - 1] : 0, axes = hb_ot_var_get_axis_count(face);
        if (coords_count > axes)
            coords_count = axes;
        int coords[256] = {0};
        if (size > coords_count + 1)
            for (unsigned i = 0; i < coords_count; i++)
                coords[i] = ((int)data[size - coords_count + i - 1] - 128) * 10;
        hb_font_set_var_coords_normalized(font, coords, coords_count);
        size_t n = size < sizeof text32 ? size : sizeof text32;
        memcpy(text32, data + size - n, n);
    }
    fuzz_malformed += malformed;
    long glyphs = 0;
    int bad = 0;
    hb_buffer_t *buffer;
    if (!malformed) { /* upstream returns before shaping a malformed one */
        buffer = hb_buffer_create();
        hb_buffer_set_flags(buffer, HB_BUFFER_FLAG_VERIFY);
        hb_buffer_add_utf8(buffer, "ABCDEXYZ123@_%&)*$!", -1, 0, -1);
        hb_buffer_guess_segment_properties(buffer);
        if (hb_shape_full(font, buffer, NULL, 0, NULL)) {
            bad |= !whole(buffer, 0, 19, 1);
            glyphs += hb_buffer_get_length(buffer);
        }
        hb_buffer_destroy(buffer);

        text32[10] = (uint32_t)(test_font(font, text32[15]) % 256);
        buffer = hb_buffer_create();
        hb_buffer_add_utf32(buffer, text32, 16, 0, -1);
        hb_buffer_guess_segment_properties(buffer);
        bad |= !hb_shape_full(font, buffer, NULL, 0, NULL) || !hb_buffer_allocation_successful(buffer) ||
               !whole(buffer, 0, 16, 1);
        glyphs += hb_buffer_get_length(buffer);
        hb_buffer_destroy(buffer);
    }
    hb_font_destroy(font);
    hb_face_destroy(face);

    /* WebKit's way: the text's low halves as UTF-16 (lone surrogates
     * among them), at 14 px, the face on the bytes and table by table. */
    uint16_t units[16];
    for (int i = 0; i < 16; i++)
        units[i] = (uint16_t)text32[i];
    buffer = hb_buffer_create();
    for (int tables = 0; tables < 2; tables++) {
        struct webkit_font w;
        webkit_font_open(&w, blob, 0, tables, 14, NULL, 0);
        bad |= !webkit_shape(&w, buffer, units, 16, 2, 12, "en", USCRIPT_COMMON, tables, 1) || !whole(buffer, 2, 14, 0);
        glyphs += hb_buffer_get_length(buffer);
        webkit_font_close(&w);
    }
    hb_buffer_destroy(buffer);
    hb_blob_destroy(blob);
    return bad ? -1 : glyphs;
}

static void fuzzing_corpus(void) {
    char **names;
    int count = list_directory("fuzz", &names), read = 0, bad = 0;
    long long glyphs = 0;
    for (int i = 0; i < count; i++) {
        char path[512];
        snprintf(path, sizeof path, "fuzz/%s", names[i]);
        size_t size = 0;
        char *data = read_file(path, &size);
        if (!data) {
            printf("harfbuzz-test: cannot read %s\n", path);
            continue;
        }
        read++;
        long got = fuzz_one((const unsigned char *)data, size);
        if (got < 0) {
            bad++;
            printf("harfbuzz-test: fuzzing corpus: %s failed or broke a buffer\n", names[i]);
        } else {
            glyphs += got;
        }
        free(data);
    }
    free_names(names, count);
    printf("harfbuzz-test: upstream's fuzzing corpus: %d of %d files (%d malformed for upstream's fuzzer), %d bad, %lld glyphs\n",
           read, count, fuzz_malformed, bad, glyphs);
    check(count == 542 && read == count && bad == 0 && fuzz_malformed == 0);
    check(glyphs == 32454);
}

static void hostile_misc(void) {
    /* 100 000 characters at once: Devanagari conjuncts among Latin and
     * Arabic. */
    hb_face_t *face = hb_face_create_from_file_or_fail("NotoSansDevanagari-Regular.ttf", 0);
    check(face != NULL);
    if (face) {
        hb_font_t *font = hb_font_create(face);
        static hb_codepoint_t text[100000];
        static const hb_codepoint_t unit[] = {0x0915, 0x094D, 0x0937, 0x093F, 0x0020, 'a', 0x0644, 0x0627, 0x0930, 0x094D};
        for (unsigned i = 0; i < 100000; i++)
            text[i] = unit[i % 10];
        hb_buffer_t *buffer = hb_buffer_create();
        hb_buffer_add_codepoints(buffer, text, 100000, 0, 100000);
        hb_buffer_set_direction(buffer, HB_DIRECTION_LTR);
        hb_buffer_set_script(buffer, HB_SCRIPT_DEVANAGARI);
        check(hb_shape_full(font, buffer, NULL, 0, NULL) && hb_buffer_allocation_successful(buffer));
        check(whole(buffer, 0, 100000, 1) && hb_buffer_get_length(buffer) == 70001);
        printf("harfbuzz-test: 100000 characters gave %u glyphs\n", hb_buffer_get_length(buffer));
        hb_buffer_destroy(buffer);
        hb_font_destroy(font);
        hb_face_destroy(face);
    }
    /* Not a font at all, and no file. */
    hb_blob_t *blob = hb_blob_create("not a font, not at all", 22, HB_MEMORY_MODE_READONLY, NULL, NULL);
    check(hb_face_count(blob) == 0);
    face = hb_face_create(blob, 0);
    check(hb_face_get_glyph_count(face) == 0 && hb_face_get_upem(face) == 1000);
    hb_face_destroy(face);
    hb_blob_destroy(blob);
    check(hb_face_create_from_file_or_fail("no-such-font.ttf", 0) == NULL);
}

/* Language tags as a page gives them (the lang attribute), through
 * hb_language_from_string and hb_ot_tags_from_script_and_language, and
 * shaped with: 64 KB long, non-ASCII, empty, lone separators, HarfBuzz's
 * own private-use forms broken, and many distinct ones. HarfBuzz keeps
 * every distinct tag in a list it never frees (on the WebKit
 * integration list in design section 9: a page can grow it). */
static void hostile_languages(void) {
    static char long_tag[65536];
    memset(long_tag, 'a', sizeof long_tag - 1);
    for (size_t i = 8; i < sizeof long_tag - 1; i += 9)
        long_tag[i] = '-';
    hb_language_t whole_tag = hb_language_from_string(long_tag, -1);
    hb_language_t cut_tag = hb_language_from_string(long_tag, (int)sizeof long_tag - 1);
    check(whole_tag != HB_LANGUAGE_INVALID && strlen(hb_language_to_string(whole_tag)) == sizeof long_tag - 1);
    check(cut_tag != HB_LANGUAGE_INVALID && strlen(hb_language_to_string(cut_tag)) == 63 && cut_tag != whole_tag);
    check(hb_language_from_string("", -1) == HB_LANGUAGE_INVALID && hb_language_from_string("en", 0) == HB_LANGUAGE_INVALID &&
          hb_language_from_string(NULL, -1) == HB_LANGUAGE_INVALID);
    check(hb_language_from_string("EN_us", -1) == hb_language_from_string("en-US", -1) &&
          strcmp(hb_language_to_string(hb_language_from_string("EN_us", -1)), "en-us") == 0);
    /* A byte with no place in a tag ends it as HarfBuzz keeps it. */
    check(strcmp(hb_language_to_string(hb_language_from_string("de\xc3\xa9-x", -1)), "de") == 0);
    check(strcmp(hb_language_to_string(hb_language_from_string("\xe6\x97\xa5\xe6\x9c\xac", -1)), "") == 0);
    check(strcmp(hb_language_to_string(hb_language_from_string("-", -1)), "-") == 0);
    static const char *const tags[] = {
        "-", "--", "_", "x", "x-", "-x-", "x-hbsc", "x-hbsc-", "x-hbscZZZZ", "x-hbsc-ffffffff", "x-hbot", "x-hbot-",
        "x-hbotABCDEFGH", "zh-x-hbot-x-hbsc", "zh-Hant-HK-x-hbot-x", "und-Zzzz", "qaa-qtz", "i-klingon", "sgn-BE-FR",
        "zh-min-nan", "art-lojban", "en-GB-oed", "\xc3\xa9", "\xff\xfe\xfd", "a\tb", "ar-\x01", "1234", "12-34-56-78",
        NULL, /* the long tag */
    };
    enum { TAGS = sizeof tags / sizeof tags[0] };
    size_t size;
    char *data = read_file("DejaVuSans.ttf", &size);
    check(data != NULL);
    if (!data)
        return;
    hb_blob_t *blob = hb_blob_create(data, (unsigned)size, HB_MEMORY_MODE_READONLY, data, free);
    hb_face_t *face = hb_face_create(blob, 0);
    hb_font_t *font = hb_font_create(face);
    hb_buffer_t *buffer = hb_buffer_create();
    static const char text[] = "(office \xd9\x85\xd8\xb1\xd8\xad\xd8\xa8\xd8\xa7 fi)";
    static const hb_script_t scripts[] = {HB_SCRIPT_LATIN, HB_SCRIPT_ARABIC, HB_SCRIPT_COMMON, HB_SCRIPT_INVALID};
    unsigned long shapes = 0, failed = 0, broken = 0, tag_total = 0;
    uint64_t glyphs = 0;
    char made[32];
    for (int t = 0; t < TAGS + 500; t++) {
        const char *name = t < TAGS ? tags[t] : made;
        if (t < TAGS && !name)
            name = long_tag;
        if (t >= TAGS)
            snprintf(made, sizeof made, "x-hbt-%d", t - TAGS); /* distinct tags, each a new plan */
        hb_language_t language = hb_language_from_string(name, -1);
        for (int k = 0; k < 4; k++) {
            hb_tag_t script_tags[8], language_tags[8];
            unsigned script_count = 8, language_count = 8;
            hb_ot_tags_from_script_and_language(scripts[k], language, &script_count, script_tags, &language_count,
                                                language_tags);
            tag_total += script_count + language_count;
            for (unsigned i = 0; i < language_count; i++)
                hb_ot_tag_to_language(language_tags[i]);
            hb_buffer_reset(buffer);
            hb_buffer_add_utf8(buffer, text, -1, 0, -1);
            hb_buffer_set_language(buffer, language);
            if (scripts[k] != HB_SCRIPT_INVALID)
                hb_buffer_set_script(buffer, scripts[k]);
            hb_buffer_guess_segment_properties(buffer);
            int ok = hb_shape_full(font, buffer, NULL, 0, NULL) && hb_buffer_allocation_successful(buffer);
            shapes++;
            if (!ok)
                failed++;
            else if (!whole(buffer, 0, (unsigned)strlen(text), 0))
                broken++;
            else
                glyphs += hb_buffer_get_length(buffer);
        }
    }
    /* Many more distinct tags, looked up again: the same language each time. */
    int same = 1;
    for (int i = 0; i < 2000; i++) {
        snprintf(made, sizeof made, "x-hbl-%d", i);
        hb_language_t first = hb_language_from_string(made, -1);
        same = same && first != HB_LANGUAGE_INVALID && hb_language_from_string(made, -1) == first &&
               strcmp(hb_language_to_string(first), made) == 0;
    }
    check(same);
    printf("harfbuzz-test: language tags: %lu shapes (%llu glyphs), %lu failed, %lu broken; %lu OpenType tags\n", shapes,
           (unsigned long long)glyphs, failed, broken, tag_total);
    check(shapes == (TAGS + 500) * 4 && failed == 0 && broken == 0);
    check(glyphs == 32810 && tag_total == 1629);
    hb_buffer_destroy(buffer);
    hb_font_destroy(font);
    hb_face_destroy(face);
    hb_blob_destroy(blob);
}

/* ---- 7. threads ---- */

/* WebKit shapes on more than one thread (each its own font cache, so its
 * own faces and fonts, over the same font bytes); HarfBuzz's globals
 * (the shaper list, languages, Unicode functions, its own font
 * functions, a face's tables) start lazily. Run first, from a cold
 * start: four threads at once, each shaping WebKit's way on its own
 * faces, and HarfBuzz's own way with fonts over two faces they share,
 * 20 times; each answer compared with the known one, and the shared
 * faces' answers again from the main thread after them. No check() in
 * the threads: they count their mismatches. */
#define THREAD_ROUNDS 20

struct thread_case {
    const char *font, *language, *text, *expected;
    UScriptCode script;
    int rtl;
};

static const struct thread_case thread_cases[] = {
    {"DejaVuSans.ttf", "en", "(office fluffy)",
     "[o=1+655360|uniFB03=2+983040|c=5+589824|e=6+655360|space=7+327680|fl=8+655360|u=10+655360|uniFB00=11+720896|y=13+589824]",
     USCRIPT_LATIN, 0},
    {"DejaVuSans.ttf", "he", "(שָׁלוֹם)",
     "[uni05DD=7+720896|uni05B9=6+0|uni05D5=5+262144|uni05DC=4+589824|uni05B8=2+0|uni05C1=3+0|uni05E9=1+720896]",
     USCRIPT_HEBREW, 1},
    {"DejaVuSans.ttf", "ar", "(مرحبا)",
     "[uniFE8E=5+327680|uniFE92=4+327680|uniFEA3=3+655360|uniFEAE=2+589824|uniFEE3=1+589824]", USCRIPT_ARABIC, -1},
    {"NotoSansDevanagari-Regular.ttf", "hi", "(क्षत्रिय हिन्दी)",
     "[gid176=1+720896|gid604=7+262144|gid266=4+589824|gid49=8+589824|gid1=9+262144|gid604=11+262144|gid59=10+524288|"
     "gid199=12+341836|gid40=14+524288|gid650=15+262144]",
     USCRIPT_DEVANAGARI, 0},
};

/* The two shared faces' texts: Latin in DejaVu Sans, Urdu in Nastaliq. */
static const char *const shared_texts[] = {
    "office AVATAR fi",
    "\xd9\x85\xd8\xb1\xd8\xad\xd8\xa8\xd8\xa7 \xd8\xa8\xd8\xa7\xd9\x84\xd8\xb9\xd8\xa7\xd9\x84\xd9\x85"};
/* Their known answers (hb-shape of this release on the host, its
 * default font functions, guessed segment properties). */
static const char *const shared_expected[] = {
    "[o=0+1253|uniFB03=1+1980|c=4+1126|e=5+1260|space=6+651|A=7+1270|V=8+1270|A=9+1242|T=10+1092|"
    "A=11+1401|R=12+1423|space=13+651|fi=14+1290]",
    "[MeemFin=23+438|sp0=21+0|LamIni.outD2=21@0,573+254|AlefFin=19+263|AinMed.inT3outT1=17+261|sp0=15+0|"
    "LamIni.outT3=15@0,95+411|AlefFin.narrow=13+239|OneDotBelowNS=11@73,-165+0|sp0=11+0|BehxIni.A=11+236|"
    "space=10+132|AlefFin=8+263|OneDotBelowNS=6@211,-84+0|BehxMed.inT2outT1=6+267|sp0=4+0|"
    "HahIni.outT2=4@0,145+459|RehFin=2+382|MeemIni.r=0@0,146+185]"};

struct shaper_thread {
    hb_face_t *shared[2];
    int wrong;
};

static int shared_shape(hb_face_t *face, const char *text, char *out, size_t size) {
    hb_font_t *font = hb_font_create(face);
    hb_buffer_t *buffer = hb_buffer_create();
    hb_buffer_add_utf8(buffer, text, -1, 0, -1);
    hb_buffer_guess_segment_properties(buffer);
    int ok = hb_shape_full(font, buffer, NULL, 0, NULL) && hb_buffer_allocation_successful(buffer);
    if (ok)
        glyph_string(buffer, font, out, size);
    hb_buffer_destroy(buffer);
    hb_font_destroy(font);
    return ok;
}

static void *shaper(void *argument) {
    struct shaper_thread *t = argument;
    unsigned long calls[5] = {0};
    for (int round = 0; round < THREAD_ROUNDS; round++) {
        for (size_t c = 0; c < sizeof thread_cases / sizeof thread_cases[0]; c++) {
            const struct thread_case *k = &thread_cases[c];
            char out[1024];
            if (!webkit_shaped(k->font, round % 2, NULL, k->language, k->script, k->rtl, 1, k->text, out, sizeof out, calls) ||
                strcmp(out, k->expected) != 0)
                t->wrong++;
        }
        for (int f = 0; f < 2; f++) {
            char out[1024];
            if (!shared_shape(t->shared[f], shared_texts[f], out, sizeof out) || strcmp(out, shared_expected[f]) != 0)
                t->wrong++;
        }
    }
    return NULL;
}

static void threads(void) {
    static const char *const shared_fonts[] = {"DejaVuSans.ttf", "fonts/NotoNastaliqUrdu-Regular.ttf"};
    hb_face_t *shared[2];
    for (int f = 0; f < 2; f++) {
        size_t size;
        char *data = read_file(shared_fonts[f], &size);
        check(data != NULL);
        hb_blob_t *blob = data ? hb_blob_create(data, (unsigned)size, HB_MEMORY_MODE_READONLY, data, free) : hb_blob_get_empty();
        shared[f] = hb_face_create(blob, 0);
        hb_blob_destroy(blob);
    }
    /* WebKit's harfBuzzFontFunctions() keeps its font functions in a
     * plain static pointer made on first use, with no lock or call_once:
     * threads that shape first at once race to make them (on the WebKit
     * patch list, design section 9). Made here before the threads, so
     * the test shapes the library, not that race. */
    webkit_funcs();
    pthread_t thread[4];
    static struct shaper_thread work[4];
    int started[4], count = 0, wrong = 0;
    for (int i = 0; i < 4; i++) {
        memset(&work[i], 0, sizeof work[i]);
        work[i].shared[0] = shared[0];
        work[i].shared[1] = shared[1];
        started[i] = pthread_create(&thread[i], NULL, shaper, &work[i]) == 0;
        count += started[i];
    }
    check(count == 4);
    for (int i = 0; i < 4; i++)
        if (started[i])
            pthread_join(thread[i], NULL);
    /* The shared faces' answers, now from the main thread alone. */
    char alone[2][1024] = {{0}}; /* read below even after a failed shape */
    for (int f = 0; f < 2; f++) {
        check(shared_shape(shared[f], shared_texts[f], alone[f], sizeof alone[f]) && strcmp(alone[f], shared_expected[f]) == 0);
        if (strcmp(alone[f], shared_expected[f]) != 0)
            printf("harfbuzz-test: shared face %d gave %s\n", f, alone[f]);
    }
    for (int i = 0; i < 4; i++)
        if (started[i])
            wrong += work[i].wrong;
    printf("harfbuzz-test: four threads from a cold start: %d shapes each, %d answers wrong\n",
           THREAD_ROUNDS * (int)(sizeof thread_cases / sizeof thread_cases[0] + 2), wrong);
    check(wrong == 0);
    /* A shape the known answers say something of: DejaVu's "fi" ligature. */
    check(strstr(alone[0], "|fi=") != NULL);
    hb_face_destroy(shared[0]);
    hb_face_destroy(shared[1]);
}

int main(void) {
    port_start();
    threads();
    library();
    icu();
    shaping_tests();
    webkit_way();
    math();
    hostile_fonts();
    hostile_strings();
    fuzzing_corpus();
    hostile_misc();
    hostile_languages();
    return port_done();
}
