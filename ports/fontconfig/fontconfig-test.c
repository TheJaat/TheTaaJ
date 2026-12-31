/* fontconfig-test.c - Fontconfig 2.19.0 on TheTaaJ (ports/fontconfig,
 * webkit-1), run in a boot with its files beside it
 * (tools/port-boot-test.sh): fonts/ as TheTaaJ's /fonts has it, with
 * TheTaaJ's configuration in fonts/fontconfig/fonts.conf, and upstream's
 * test fonts in upstream/.
 *
 * It checks, on both machines, with the same answers:
 * - the version, and the configuration as shipped: loaded the way
 *   WebKit loads it (FONTCONFIG_FILE, then FcConfigReference(NULL), the
 *   call FontCacheSkia.cpp makes), with only its font directory moved
 *   to this disk; every font of the disk found, nothing else; no cache
 *   written anywhere (the cache directory, /fonts/fontconfig/cache, is
 *   not this program's to write);
 * - family matching as Skia's SkFontMgr_fontconfig makes it
 *   (onMatchFamilyStyle: the family and style, substitution, then a
 *   match whose family must be one of the strong ones asked for, which
 *   Skia finds by its is_weak trick, copied here and checked against
 *   FcPatternGetWithBinding), for families, faces and the generic
 *   families, with known answers;
 * - fallback for a character no family has, as WebKit's
 *   SkiaSystemFallbackFontCache finds it (FcFontSort for the locale,
 *   then the font whose charset misses fewest of the cluster's
 *   characters) and as Skia's onMatchFamilyStyleCharacter does: CJK,
 *   Arabic, Devanagari, Thai, emoji, and a character no font has;
 * - hostile configurations: broken XML, entity expansion, external
 *   entities (never read), include loops, deep nesting, huge values,
 *   bad numbers and expressions, and 600 changed copies of the shipped
 *   file; each refused or taken, never more, and the configuration
 *   still answering after;
 * - hostile fonts: upstream's broken and odd fonts, and changed and cut
 *   copies of DejaVu Sans, queried from memory and scanned from a
 *   directory;
 * - threads: four matching and sorting at once on the shared
 *   configuration, against the answers of one;
 * - upstream's own tests (test/test-*.c, twenty of them), each passing.
 */
#define PORT_TEST "fontconfig-test"
#include "port-test.h"

#include <dirent.h>
#include <stddef.h>
#include <errno.h>
#include <fontconfig/fontconfig.h>
#include <ft2build.h>
#include FT_FREETYPE_H
#include <fontconfig/fcfreetype.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

/* Pinned counts of the changed inputs, the same on both machines (with
 * this release's expat and FreeType's port: a host build with other
 * releases of those counts others). */
/* The fonts the shipped configuration finds on the test's disk. */
#define FONTS 21
#define TAKEN_CONFIGURATIONS 87
#define QUERIED_FONTS 637
#define FONTS_WITH_CHARACTERS 632
#define SCANNED_FONTS 37

static char cwd[1024]; /* the directory this program runs in, "" for / */
static char test_conf[1200];

static unsigned char *read_file(const char *path, size_t *size) {
    FILE *file = fopen(path, "rb");
    if (!file)
        return NULL;
    size_t capacity = 1 << 16, used = 0;
    unsigned char *data = malloc(capacity + 1);
    while (data) {
        size_t got = fread(data + used, 1, capacity - used, file);
        used += got;
        if (used < capacity)
            break;
        capacity *= 2;
        unsigned char *bigger = realloc(data, capacity + 1);
        if (!bigger) {
            free(data);
            data = NULL;
        }
        data = bigger;
    }
    fclose(file);
    if (data) {
        data[used] = 0;
        *size = used;
    }
    return data;
}

static int write_file(const char *path, const void *data, size_t size) {
    FILE *file = fopen(path, "wb");
    if (!file)
        return 0;
    int ok = fwrite(data, 1, size, file) == size;
    return fclose(file) == 0 && ok;
}

/* TEXT with every FROM replaced by TO (a new string). */
static char *replace(const char *text, const char *from, const char *to) {
    size_t count = 0, from_len = strlen(from), to_len = strlen(to);
    for (const char *p = strstr(text, from); p; p = strstr(p + from_len, from))
        count++;
    char *out = malloc(strlen(text) + count * to_len + 1);
    if (!out)
        return NULL;
    char *o = out;
    const char *p = text;
    for (const char *q = strstr(p, from); q; q = strstr(p, from)) {
        memcpy(o, p, (size_t)(q - p));
        o += q - p;
        memcpy(o, to, to_len);
        o += to_len;
        p = q + from_len;
    }
    strcpy(o, p);
    return out;
}

static const char *base_name(const char *path) {
    const char *slash = strrchr(path, '/');
    return slash ? slash + 1 : path;
}

/* ---- the configuration as shipped ---- */

static char *shipped;          /* fonts/fontconfig/fonts.conf as on the disk */
static char *shipped_here;     /* the same, its fonts directory this disk's */

static void configuration(void) {
    check(FcGetVersion() == 21900);
    size_t size = 0;
    shipped = (char *)read_file("fonts/fontconfig/fonts.conf", &size);
    check(shipped != NULL && size > 1000);
    if (!shipped)
        exit(port_done());
    /* The system's font directory, and the rule that keeps this
     * configuration's directory out, moved to this disk. The cache
     * directory is moved too: this program's / is the disk, which it may
     * write, so /fonts/fontconfig/cache would be made. On TheTaaJ
     * programs may only read /fonts; here a cache directory below a
     * plain file, which cannot be made, stands for that. */
    check(strstr(shipped, "<dir>/fonts</dir>") != NULL);
    check(strstr(shipped, "<glob>/fonts/fontconfig*</glob>") != NULL);
    check(strstr(shipped, "<glob>/fonts/DejaVuSansMono-*.ttf</glob>") != NULL);
    check(strstr(shipped, "<glob>/fonts/ime*</glob>") != NULL);
    check(strstr(shipped, "<cachedir>/fonts/fontconfig/cache</cachedir>") != NULL);
    check(strstr(shipped, "prefix=\"xdg\"") == NULL);
    check(write_file("unwritable", "a file, not a directory", 23));
    /* Its paths made this directory's. */
    static const char *const paths[][2] = {
        {"<dir>/fonts</dir>", "<dir>%s/fonts</dir>"},
        {"<glob>/fonts/fontconfig*</glob>", "<glob>%s/fonts/fontconfig*</glob>"},
        {"<glob>/fonts/DejaVuSansMono-*.ttf</glob>", "<glob>%s/fonts/DejaVuSansMono-*.ttf</glob>"},
        {"<glob>/fonts/ime*</glob>", "<glob>%s/fonts/ime*</glob>"},
        {"<cachedir>/fonts/fontconfig/cache</cachedir>", "<cachedir>%s/unwritable/cache</cachedir>"},
    };
    char *text = strdup(shipped);
    for (size_t i = 0; text && i < sizeof paths / sizeof paths[0]; i++) {
        char element[1200];
        snprintf(element, sizeof element, paths[i][1], cwd);
        char *next = replace(text, paths[i][0], element);
        free(text);
        text = next;
    }
    shipped_here = text;
    check(shipped_here != NULL);
    snprintf(test_conf, sizeof test_conf, "%s/test-fonts.conf", cwd);
    check(shipped_here && write_file(test_conf, shipped_here, strlen(shipped_here)));
    check(setenv("FONTCONFIG_FILE", test_conf, 1) == 0);
    /* No home: the user's directory, ~/.local/share/fonts, is then none. */
    unsetenv("HOME");

    /* As FontCacheSkia.cpp: the current configuration, made on first use. */
    FcConfig *config = FcConfigReference(NULL);
    check(config != NULL);
    FcFontSet *system = FcConfigGetFonts(config, FcSetSystem);
    check(system != NULL);
    int fonts = system ? system->nfont : 0;
    printf("fontconfig-test: %d fonts in the shipped configuration\n", fonts);
    /* fonts/disk's 14 but the terminal's 3 cut faces of DejaVu Sans
     * Mono, mono/'s 4, sans/'s 4, serif/'s 2; not fonts.conf, not the
     * licences. */
    check(fonts == FONTS);
    int outside = 0, here = 0, cut = 0, mono = 0;
    char cut_prefix[1200], mono_prefix[1200];
    snprintf(cut_prefix, sizeof cut_prefix, "%s/fonts/DejaVuSansMono", cwd);
    snprintf(mono_prefix, sizeof mono_prefix, "%s/fonts/mono/DejaVuSansMono", cwd);
    for (int i = 0; i < fonts; i++) {
        FcChar8 *file = NULL;
        if (FcPatternGetString(system->fonts[i], FC_FILE, 0, &file) != FcResultMatch)
            outside++;
        else if (strncmp((const char *)file, cwd, strlen(cwd)) != 0 || strstr((const char *)file, "/fonts/fontconfig"))
            outside++;
        else {
            here++;
            cut += strncmp((const char *)file, cut_prefix, strlen(cut_prefix)) == 0;
            mono += strncmp((const char *)file, mono_prefix, strlen(mono_prefix)) == 0;
        }
    }
    check(outside == 0 && here == FONTS && cut == 0 && mono == 4);
    /* No cache directory but the one named, which cannot be made. */
    char named[1200];
    snprintf(named, sizeof named, "%s/unwritable/cache", cwd);
    FcStrList *list = FcConfigGetCacheDirs(config);
    int cache_dirs = 0, named_cache = 0;
    FcChar8 *name;
    while (list && (name = FcStrListNext(list))) {
        cache_dirs++;
        named_cache += strcmp((const char *)name, named) == 0;
    }
    FcStrListDone(list);
    check(cache_dirs == 1 && named_cache == 1);
    /* Nothing written: no cache, no CACHEDIR.TAG, no .uuid. */
    struct stat st;
    const char *places[] = {"unwritable/cache", "fonts/fontconfig/cache", "fonts/.uuid", "fonts/sans/.uuid", "fonts/mono/.uuid",
                            "CACHEDIR.TAG", "cache"};
    for (size_t i = 0; i < sizeof places / sizeof places[0]; i++)
        check(stat(places[i], &st) != 0);
    check(stat("unwritable", &st) == 0 && st.st_size == 23);
    FcConfigDestroy(config);
}

/* ---- the patch's own paths (fcinit.c) ---- */

/* The strings of LIST, each a line, into OUT. */
static void list_strings(FcStrList *list, char *out, size_t size) {
    out[0] = 0;
    FcChar8 *item;
    while (list && (item = FcStrListNext(list))) {
        size_t used = strlen(out);
        snprintf(out + used, size - used, "%s\n", (const char *)item);
    }
    FcStrListDone(list);
}

static void patched_init(void) {
    /* A user's home and XDG's directories, each offering what the patch
     * keeps out: a configuration (naming a font directory and a cache
     * directory of its own) and fonts. */
    char home[1200], xdg_config[1200], xdg_cache[1200], xdg_data[1200], path[1300], expected[4000], got[4000];
    snprintf(home, sizeof home, "%s/home", cwd);
    snprintf(xdg_config, sizeof xdg_config, "%s/xdg-config", cwd);
    snprintf(xdg_cache, sizeof xdg_cache, "%s/xdg-cache", cwd);
    snprintf(xdg_data, sizeof xdg_data, "%s/xdg-data", cwd);
    check(mkdir(home, 0755) == 0 && mkdir(xdg_config, 0755) == 0 && mkdir(xdg_data, 0755) == 0);
    snprintf(path, sizeof path, "%s/fontconfig", xdg_config);
    check(mkdir(path, 0755) == 0);
    snprintf(path, sizeof path, "%s/fontconfig/fonts.conf", xdg_config);
    const char *users = "<fontconfig><dir>/users-fonts</dir><cachedir>/users-cache</cachedir></fontconfig>";
    check(write_file(path, users, strlen(users)));
    /* The system's cache directory as programs find it: not one they
     * may make or write (here, where this program runs in / on a disk
     * it may write, a plain file in its place; the fallback builds its
     * fonts at once, and would write a cache where it could). */
    char system_cache[1200];
    snprintf(system_cache, sizeof system_cache, "%s/fonts/fontconfig/cache", cwd);
    check(write_file(system_cache, "a file, not a directory", 23));
    check(setenv("HOME", home, 1) == 0 && setenv("XDG_CONFIG_HOME", xdg_config, 1) == 0 &&
          setenv("XDG_CACHE_HOME", xdg_cache, 1) == 0 && setenv("XDG_DATA_DIRS", xdg_data, 1) == 0);

    /* A configuration naming no cache directory: the system's alone
     * (upstream adds the user's, $XDG_CACHE_HOME/fontconfig). */
    char own[1200];
    snprintf(own, sizeof own, "%s/no-cachedir.conf", cwd);
    char text[1400];
    snprintf(text, sizeof text, "<fontconfig><dir>%s/fonts/serif</dir></fontconfig>", cwd);
    check(write_file(own, text, strlen(text)));
    check(setenv("FONTCONFIG_FILE", own, 1) == 0);
    FcConfig *config = FcInitLoadConfig();
    check(config != NULL);
    if (config) {
        list_strings(FcConfigGetCacheDirs(config), got, sizeof got);
        check(strcmp(got, "/fonts/fontconfig/cache\n") == 0);
        FcConfigDestroy(config);
    }

    /* No configuration file: the fallback configuration. The system's
     * fonts and the user's own, the system's cache directory, nothing
     * from XDG_DATA_DIRS, XDG_CACHE_HOME or the user's configuration
     * (upstream's fallback reads all three). */
    snprintf(own, sizeof own, "%s/no-such.conf", cwd);
    check(setenv("FONTCONFIG_FILE", own, 1) == 0);
    config = FcInitLoadConfig();
    check(config != NULL);
    if (config) {
        list_strings(FcConfigGetCacheDirs(config), got, sizeof got);
        check(strcmp(got, "/fonts/fontconfig/cache\n") == 0);
        list_strings(FcConfigGetConfigDirs(config), got, sizeof got);
        check(strstr(got, xdg_config) == NULL);
        /* The system's fonts and the user's first; then only
         * directories within /fonts (where this program runs in /,
         * /fonts is the test's own, and its directories are listed). */
        list_strings(FcConfigGetFontDirs(config), got, sizeof got);
        snprintf(expected, sizeof expected, "/fonts\n%s/.local/share/fonts\n", home);
        int shape = strncmp(got, expected, strlen(expected)) == 0;
        for (char *line = got + (shape ? strlen(expected) : 0); shape && *line;) {
            char *end = strchr(line, '\n');
            shape = end && strncmp(line, "/fonts/", 7) == 0;
            line = end ? end + 1 : line;
        }
        check(shape);
        if (!shape)
            printf("fontconfig-test: the fallback's font directories:\n%s", got);
        list_strings(FcConfigGetConfigFiles(config), got, sizeof got);
        check(strstr(got, xdg_config) == NULL);
        FcConfigDestroy(config);
    }
    /* Nothing written: no cache directory in the user's home, the
     * system's still the plain file. */
    struct stat st;
    check(stat(xdg_cache, &st) != 0);
    check(stat(system_cache, &st) == 0 && S_ISREG(st.st_mode) && st.st_size == 23);
    check(unlink(system_cache) == 0);

    /* Back as the other parts expect. */
    check(setenv("FONTCONFIG_FILE", test_conf, 1) == 0);
    unsetenv("HOME");
    unsetenv("XDG_CONFIG_HOME");
    unsetenv("XDG_CACHE_HOME");
    unsetenv("XDG_DATA_DIRS");
}

/* ---- Skia's family matching (SkFontMgr_fontconfig.cpp) ---- */

/* Skia's is_weak: whether the pattern's ID-th value of OBJECT is weak,
 * found by its effect on matching (a weak family is scored after the
 * language, a strong one before). */
enum weakness { WEAK, STRONG, NO_ID };

static enum weakness is_weak(FcPattern *pattern, const char *object, int id) {
    FcObjectSet *only = FcObjectSetBuild(object, (char *)NULL);
    FcPattern *minimal = FcPatternFilter(pattern, only);
    FcObjectSetDestroy(only);
    FcBool has_id = FcTrue;
    for (int i = 0; has_id && i < id; i++)
        has_id = FcPatternRemove(minimal, object, 0);
    FcValue value;
    if (!has_id || FcPatternGet(minimal, object, 0, &value) != FcResultMatch) {
        FcPatternDestroy(minimal);
        return NO_ID;
    }
    while (has_id)
        has_id = FcPatternRemove(minimal, object, 1);
    FcFontSet *set = FcFontSetCreate();
    FcLangSet *strong_langs = FcLangSetCreate();
    FcLangSetAdd(strong_langs, (const FcChar8 *)"nomatchlang");
    FcPattern *strong = FcPatternDuplicate(minimal);
    FcPatternAddLangSet(strong, FC_LANG, strong_langs);
    FcLangSet *weak_langs = FcLangSetCreate();
    FcLangSetAdd(weak_langs, (const FcChar8 *)"matchlang");
    FcPattern *weak = FcPatternCreate();
    FcPatternAddString(weak, object, (const FcChar8 *)"nomatchstring");
    FcPatternAddLangSet(weak, FC_LANG, weak_langs);
    FcFontSetAdd(set, strong);
    FcFontSetAdd(set, weak);
    FcPatternAddLangSet(minimal, FC_LANG, weak_langs);
    FcConfig *config = FcConfigCreate();
    FcFontSet *sets[1] = {set};
    FcResult result;
    FcPattern *match = FcFontSetMatch(config, sets, 1, minimal, &result);
    enum weakness answer = STRONG;
    FcLangSet *match_langs;
    if (match && FcPatternGetLangSet(match, FC_LANG, 0, &match_langs) == FcResultMatch &&
        FcLangSetHasLang(match_langs, (const FcChar8 *)"matchlang") == FcLangEqual)
        answer = WEAK;
    if (match)
        FcPatternDestroy(match);
    FcConfigDestroy(config);
    FcFontSetDestroy(set);
    FcLangSetDestroy(strong_langs);
    FcLangSetDestroy(weak_langs);
    FcPatternDestroy(minimal);
    return answer;
}

static int binding_disagreements;

/* Skia's remove_weak: every value of OBJECT after the last strong one
 * removed. Each value's weakness is also read by FcPatternGetWithBinding
 * (Fontconfig 2.12.5 and later), which must agree. */
static void remove_weak(FcPattern *pattern, const char *object) {
    FcObjectSet *only = FcObjectSetBuild(object, (char *)NULL);
    FcPattern *minimal = FcPatternFilter(pattern, only);
    FcObjectSetDestroy(only);
    int last_strong = -1, ids = 0;
    for (int id = 0;; id++) {
        enum weakness w = is_weak(minimal, object, 0);
        if (w == NO_ID) {
            ids = id;
            break;
        }
        FcValue value;
        FcValueBinding binding;
        if (FcPatternGetWithBinding(pattern, object, id, &value, &binding) != FcResultMatch ||
            (binding == FcValueBindingWeak) != (w == WEAK))
            binding_disagreements++;
        if (w == STRONG)
            last_strong = id;
        FcPatternRemove(minimal, object, 0);
    }
    FcPatternDestroy(minimal);
    if (last_strong < 0)
        return;
    for (int id = last_strong + 1; id < ids; id++)
        FcPatternRemove(pattern, object, last_strong + 1);
}

/* Skia's map_ranges and fcpattern_from_skfontstyle. */
struct map_range { float from, to; };

static int map_ranges(float value, const struct map_range *ranges, int count) {
    if (value < ranges[0].from)
        return (int)ranges[0].to;
    for (int i = 0; i < count - 1; i++)
        if (value < ranges[i + 1].from)
            return (int)(ranges[i].to + (value - ranges[i].from) * (ranges[i + 1].to - ranges[i].to) /
                                            (ranges[i + 1].from - ranges[i].from));
    return (int)ranges[count - 1].to;
}

enum { UPRIGHT, ITALIC, OBLIQUE };

static void add_style(FcPattern *pattern, int weight, int width, int slant) {
    static const struct map_range weights[] = {
        {100, FC_WEIGHT_THIN}, {200, FC_WEIGHT_EXTRALIGHT}, {300, FC_WEIGHT_LIGHT}, {350, FC_WEIGHT_DEMILIGHT},
        {380, FC_WEIGHT_BOOK}, {400, FC_WEIGHT_REGULAR}, {500, FC_WEIGHT_MEDIUM}, {600, FC_WEIGHT_DEMIBOLD},
        {700, FC_WEIGHT_BOLD}, {800, FC_WEIGHT_EXTRABOLD}, {900, FC_WEIGHT_BLACK}, {1000, FC_WEIGHT_EXTRABLACK},
    };
    static const struct map_range widths[] = {
        {1, FC_WIDTH_ULTRACONDENSED}, {2, FC_WIDTH_EXTRACONDENSED}, {3, FC_WIDTH_CONDENSED},
        {4, FC_WIDTH_SEMICONDENSED}, {5, FC_WIDTH_NORMAL}, {6, FC_WIDTH_SEMIEXPANDED},
        {7, FC_WIDTH_EXPANDED}, {8, FC_WIDTH_EXTRAEXPANDED}, {9, FC_WIDTH_ULTRAEXPANDED},
    };
    FcPatternAddInteger(pattern, FC_WEIGHT, map_ranges((float)weight, weights, 12));
    FcPatternAddInteger(pattern, FC_WIDTH, map_ranges((float)width, widths, 9));
    FcPatternAddInteger(pattern, FC_SLANT,
                        slant == ITALIC ? FC_SLANT_ITALIC : slant == OBLIQUE ? FC_SLANT_OBLIQUE : FC_SLANT_ROMAN);
}

/* Skia's AnyStringMatching on FC_FAMILY: some family of FONT is, ignoring
 * case, some family of PATTERN. */
static int family_matches(FcPattern *font, FcPattern *pattern) {
    FcChar8 *a, *b;
    for (int i = 0; FcPatternGetString(font, FC_FAMILY, i, &a) == FcResultMatch; i++)
        for (int j = 0; FcPatternGetString(pattern, FC_FAMILY, j, &b) == FcResultMatch; j++)
            if (FcStrCmpIgnoreCase(a, b) == 0)
                return 1;
    return 0;
}

/* Skia's FontAccessible: the file is there and readable (Skia then
 * scans it with FreeType; FreeType's port is tested on its own). */
static int accessible(FcPattern *font) {
    FcChar8 *file;
    return FcPatternGetString(font, FC_FILE, 0, &file) == FcResultMatch && access((const char *)file, R_OK) == 0;
}

/* onMatchFamilyStyle: the matched font's file name and its index into
 * OUT, or "-" for none. */
static void match_family_style(FcConfig *config, const char *family, int weight, int width, int slant, char *out,
                               size_t size) {
    FcPattern *pattern = FcPatternCreate();
    if (family)
        FcPatternAddString(pattern, FC_FAMILY, (const FcChar8 *)family);
    add_style(pattern, weight, width, slant);
    FcConfigSubstitute(config, pattern, FcMatchPattern);
    FcDefaultSubstitute(pattern);
    FcPattern *strong = NULL, *match_pattern = pattern;
    if (family) {
        strong = FcPatternDuplicate(pattern);
        remove_weak(strong, FC_FAMILY);
        match_pattern = strong;
    }
    FcResult result;
    FcPattern *font = FcFontMatch(config, pattern, &result);
    snprintf(out, size, "-");
    if (font && family_matches(font, match_pattern) && accessible(font)) {
        FcChar8 *file;
        int index = -1;
        FcPatternGetString(font, FC_FILE, 0, &file);
        FcPatternGetInteger(font, FC_INDEX, 0, &index);
        snprintf(out, size, "%s#%d", base_name((const char *)file), index);
    }
    if (font)
        FcPatternDestroy(font);
    if (strong)
        FcPatternDestroy(strong);
    FcPatternDestroy(pattern);
}

/* onMatchFamilyStyleCharacter: no family, the style, the character and
 * the languages. WebKit calls it only on Android and Windows (WPE takes
 * SkiaSystemFallbackFontCache, fallback() below): kept as a check of
 * Fontconfig through another of Skia's queries. */
static void match_character(FcConfig *config, const char *language, uint32_t character, char *out, size_t size) {
    FcPattern *pattern = FcPatternCreate();
    add_style(pattern, 400, 5, UPRIGHT);
    FcCharSet *set = FcCharSetCreate();
    FcCharSetAddChar(set, character);
    FcPatternAddCharSet(pattern, FC_CHARSET, set);
    FcCharSetDestroy(set);
    if (language) {
        FcLangSet *langs = FcLangSetCreate();
        FcLangSetAdd(langs, (const FcChar8 *)language);
        FcPatternAddLangSet(pattern, FC_LANG, langs);
        FcLangSetDestroy(langs);
    }
    FcConfigSubstitute(config, pattern, FcMatchPattern);
    FcDefaultSubstitute(pattern);
    FcResult result;
    FcPattern *font = FcFontMatch(config, pattern, &result);
    snprintf(out, size, "-");
    FcCharSet *has;
    if (font && FcPatternGetCharSet(font, FC_CHARSET, 0, &has) == FcResultMatch && FcCharSetHasChar(has, character) &&
        accessible(font)) {
        FcChar8 *file;
        FcPatternGetString(font, FC_FILE, 0, &file);
        snprintf(out, size, "%s", base_name((const char *)file));
    }
    if (font)
        FcPatternDestroy(font);
    FcPatternDestroy(pattern);
}

/* WebKit's SkiaSystemFallbackFontCache: FcFontSort for the locale
 * (none when empty), then the font whose charset misses fewest of
 * the cluster's characters, the first with none missing. */
static void fallback(FcConfig *config, const char *locale, const uint32_t *characters, int count, char *out,
                     size_t size) {
    FcPattern *pattern = FcPatternCreate();
    /* As WebKit: a language for any locale string, an empty one too;
     * none only for a null one. */
    if (locale) {
        FcLangSet *langs = FcLangSetCreate();
        FcLangSetAdd(langs, (const FcChar8 *)locale);
        FcPatternAddLangSet(pattern, FC_LANG, langs);
        FcLangSetDestroy(langs);
    }
    FcPatternAddBool(pattern, FC_SCALABLE, FcTrue);
    FcConfigSubstitute(config, pattern, FcMatchPattern);
    FcDefaultSubstitute(pattern);
    FcResult result;
    FcFontSet *set = FcFontSort(config, pattern, FcFalse, NULL, &result);
    FcPatternDestroy(pattern);
    FcCharSet *cluster = FcCharSetCreate();
    for (int i = 0; i < count; i++)
        FcCharSetAddChar(cluster, characters[i]);
    snprintf(out, size, "-");
    int best = -1;
    FcChar32 best_score = 0xffffffffu;
    for (int i = 0; set && i < set->nfont; i++) {
        FcCharSet *has;
        if (FcPatternGetCharSet(set->fonts[i], FC_CHARSET, 0, &has) != FcResultMatch || !accessible(set->fonts[i]))
            continue;
        FcChar32 score = FcCharSetSubtractCount(cluster, has);
        if (score < best_score) {
            best = i;
            best_score = score;
        }
        if (score == 0)
            break;
    }
    if (best >= 0) {
        FcChar8 *file;
        FcPatternGetString(set->fonts[best], FC_FILE, 0, &file);
        snprintf(out, size, "%s/%u", base_name((const char *)file), best_score);
    }
    FcCharSetDestroy(cluster);
    if (set)
        FcFontSetDestroy(set);
}

struct family_case {
    const char *family;
    int weight, width, slant;
    const char *expected;
};

/* Known answers (a host build of the same release, the same
 * configuration and fonts). */
static const struct family_case family_cases[] = {
    /* The generic families: CSS's, and what WebKit makes of its own. */
    {"serif", 400, 5, UPRIGHT, "DejaVuSerif.ttf#0"},
    {"sans-serif", 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    /* DejaVu Sans Mono's four faces, from /fonts/mono (checked above:
     * never the terminal's cut ones). */
    {"monospace", 400, 5, UPRIGHT, "DejaVuSansMono.ttf#0"},
    {"monospace", 700, 5, UPRIGHT, "DejaVuSansMono-Bold.ttf#0"},
    {"monospace", 400, 5, ITALIC, "DejaVuSansMono-Oblique.ttf#0"},
    {"monospace", 700, 5, ITALIC, "DejaVuSansMono-BoldOblique.ttf#0"},
    {"system-ui", 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    {"cursive", 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    {"fantasy", 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    {"math", 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    {"emoji", 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    /* Families and faces by name, any case. */
    {"DejaVu Sans", 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    {"dejavu sans", 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    {"DejaVu Sans", 700, 5, UPRIGHT, "DejaVuSans-Bold.ttf#0"},
    {"DejaVu Sans", 400, 5, ITALIC, "DejaVuSans-Oblique.ttf#0"},
    {"DejaVu Sans", 400, 5, OBLIQUE, "DejaVuSans-Oblique.ttf#0"},
    {"DejaVu Sans", 900, 5, ITALIC, "DejaVuSans-BoldOblique.ttf#0"},
    {"DejaVu Sans", 100, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    {"DejaVu Sans", 600, 3, UPRIGHT, "DejaVuSans-Bold.ttf#0"},
    {"DejaVu Serif", 700, 5, UPRIGHT, "DejaVuSerif-Bold.ttf#0"},
    /* No italic DejaVu Serif: the upright face (WebKit slants it). */
    {"DejaVu Serif", 400, 5, ITALIC, "DejaVuSerif.ttf#0"},
    {"Noto Sans CJK SC", 400, 5, UPRIGHT, "NotoSansCJK-Regular.ttf#0"},
    {"Noto Sans Devanagari", 700, 5, UPRIGHT, "NotoSansDevanagari-Regular.ttf#0"},
    {"Noto Sans Thai", 400, 5, UPRIGHT, "NotoSansThai-Regular.ttf#0"},
    /* A family TheTaaJ has not: none (WebKit goes on down the CSS list). */
    {"Arial", 400, 5, UPRIGHT, "-"},
    {"Times New Roman", 700, 5, ITALIC, "-"},
    {"Noto Sans", 400, 5, UPRIGHT, "-"},
    {"", 400, 5, UPRIGHT, "-"},
    /* onLegacyMakeTypeface's second try: no family at all. */
    {NULL, 400, 5, UPRIGHT, "DejaVuSans.ttf#0"},
    {NULL, 700, 5, UPRIGHT, "DejaVuSans-Bold.ttf#0"},
};

struct fallback_case {
    const char *locale;
    uint32_t characters[3];
    int count;
    const char *expected;
};

static const struct fallback_case fallback_cases[] = {
    /* CJK: Chinese, Japanese kana, Korean Hangul. */
    {"zh-cn", {0x4e2d, 0x6587}, 2, "NotoSansCJK-Regular.ttf/0"},
    {"ja", {0x3042, 0x30a2}, 2, "NotoSansCJK-Regular.ttf/0"},
    {"ko", {0xd55c}, 1, "NotoSansCJK-Regular.ttf/0"},
    {NULL, {0x4e2d}, 1, "NotoSansCJK-Regular.ttf/0"},
    {"", {0x4e2d}, 1, "NotoSansCJK-Regular.ttf/0"},
    /* The locales as WebKit gives them (BCP 47's case; und-Zsye for
     * emoji, FontCacheSkia.cpp). */
    {"zh-CN", {0x4e2d, 0x6587}, 2, "NotoSansCJK-Regular.ttf/0"},
    {"ja-JP", {0x3042, 0x30a2}, 2, "NotoSansCJK-Regular.ttf/0"},
    {"und-Zsye", {0x1f600}, 1, "DejaVuSans.ttf/0"},
    /* Arabic and Hebrew: DejaVu Sans has both. */
    {"ar", {0x0628, 0x0644}, 2, "DejaVuSans.ttf/0"},
    {"he", {0x05d0}, 1, "DejaVuSans.ttf/0"},
    /* The Indian scripts and Thai: Noto's. */
    {"hi", {0x0915, 0x093f}, 2, "NotoSansDevanagari-Regular.ttf/0"},
    {"ta", {0x0b95}, 1, "NotoSansTamil-Regular.ttf/0"},
    {"th", {0x0e01}, 1, "NotoSansThai-Regular.ttf/0"},
    /* A cluster of two scripts: TheTaaJ's CJK font has no Latin
     * (fonts/README.txt), so no font has both; of those missing one,
     * the first in the sorted list. */
    {"zh-cn", {0x4e2d, 0x0041}, 2, "DejaVuSans.ttf/1"},
    /* Emoji (WebKit's locale for them, und-Zsye): TheTaaJ has no
     * colour emoji font; DejaVu Sans draws U+1F600 in black and white,
     * not U+1F98A, which no font has: the best has one missing. */
    {"und-zsye", {0x1f600}, 1, "DejaVuSans.ttf/0"},
    {"und-zsye", {0x1f98a}, 1, "DejaVuSans.ttf/1"},
    /* A private-use character no font has (WebKit asks for none: a
     * check of the scoring). */
    {NULL, {0x10fffd}, 1, "DejaVuSans.ttf/1"},
};

struct character_case {
    const char *language;
    uint32_t character;
    const char *expected;
};

static const struct character_case character_cases[] = {
    {"zh", 0x4e2d, "NotoSansCJK-Regular.ttf"},
    {NULL, 0x4e2d, "NotoSansCJK-Regular.ttf"},
    {"ar", 0x0628, "DejaVuSans.ttf"},
    {"hi", 0x0915, "NotoSansDevanagari-Regular.ttf"},
    {"bn", 0x0995, "NotoSansBengali-Regular.ttf"},
    {"und-zsye", 0x1f600, "DejaVuSans.ttf"},
    {"und-zsye", 0x1f98a, "-"},
    {NULL, 0x0041, "DejaVuSans.ttf"},
};

static void families(void) {
    FcConfig *config = FcConfigReference(NULL);
    char out[256];
    for (size_t i = 0; i < sizeof family_cases / sizeof family_cases[0]; i++) {
        const struct family_case *c = &family_cases[i];
        match_family_style(config, c->family, c->weight, c->width, c->slant, out, sizeof out);
        check(strcmp(out, c->expected) == 0);
        if (strcmp(out, c->expected) != 0)
            printf("fontconfig-test: family '%s' %d %d %d gave %s\n", c->family ? c->family : "(none)", c->weight,
                   c->width, c->slant, out);
    }
    check(binding_disagreements == 0);
    for (size_t i = 0; i < sizeof fallback_cases / sizeof fallback_cases[0]; i++) {
        const struct fallback_case *c = &fallback_cases[i];
        fallback(config, c->locale, c->characters, c->count, out, sizeof out);
        check(strcmp(out, c->expected) == 0);
        if (strcmp(out, c->expected) != 0)
            printf("fontconfig-test: fallback '%s' U+%04X gave %s\n", c->locale ? c->locale : "(none)", (unsigned)c->characters[0], out);
    }
    for (size_t i = 0; i < sizeof character_cases / sizeof character_cases[0]; i++) {
        const struct character_case *c = &character_cases[i];
        match_character(config, c->language, c->character, out, sizeof out);
        check(strcmp(out, c->expected) == 0);
        if (strcmp(out, c->expected) != 0)
            printf("fontconfig-test: character '%s' U+%04X gave %s\n", c->language ? c->language : "(none)",
                   (unsigned)c->character, out);
    }
    /* The generic families' sorted lists start with their own font and
     * hold every font of the disk (FcFontSort untrimmed, as WebKit). */
    const char *generic[] = {"serif", "sans-serif", "monospace"};
    const char *first[] = {"DejaVuSerif.ttf", "DejaVuSans.ttf", "DejaVuSansMono.ttf"};
    for (int g = 0; g < 3; g++) {
        FcPattern *pattern = FcNameParse((const FcChar8 *)generic[g]);
        FcConfigSubstitute(config, pattern, FcMatchPattern);
        FcDefaultSubstitute(pattern);
        FcResult result;
        FcFontSet *set = FcFontSort(config, pattern, FcFalse, NULL, &result);
        FcChar8 *file = NULL;
        check(set && set->nfont == FONTS && FcPatternGetString(set->fonts[0], FC_FILE, 0, &file) == FcResultMatch &&
              strcmp(base_name((const char *)file), first[g]) == 0);
        if (set)
            FcFontSetDestroy(set);
        FcPatternDestroy(pattern);
    }
    FcConfigDestroy(config);
}

/* ---- the cache, where a program may write one ---- */

static uint64_t rng = 0x9e3779b97f4a7c15u;

static uint32_t next_random(void) {
    rng ^= rng << 13;
    rng ^= rng >> 7;
    rng ^= rng << 17;
    return (uint32_t)(rng >> 16);
}


static double now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec * 1000.0 + (double)t.tv_nsec / 1e6;
}

/* The shipped configuration with CACHEDIR (a path here, NULL for the
 * unwritable one) as its cache directory, its fonts found: the number
 * of fonts, -1 if it failed; the time in *MS. */
static int build_with_cache(const char *cachedir, double *ms, FcConfig **out) {
    char unwritable[1200], element[1200];
    snprintf(unwritable, sizeof unwritable, "<cachedir>%s/unwritable/cache</cachedir>", cwd);
    snprintf(element, sizeof element, "<cachedir>%s/%s</cachedir>", cwd, cachedir ? cachedir : "unwritable/cache");
    char *text = replace(shipped_here, unwritable, element);
    FcConfig *config = FcConfigCreate();
    double start = now_ms();
    int ok = text && config && FcConfigParseAndLoadFromMemory(config, (const FcChar8 *)text, FcTrue) &&
             FcConfigBuildFonts(config);
    *ms = now_ms() - start;
    free(text);
    FcFontSet *set = ok ? FcConfigGetFonts(config, FcSetSystem) : NULL;
    int fonts = set ? set->nfont : -1;
    if (out)
        *out = config;
    else if (config)
        FcConfigDestroy(config);
    return fonts;
}

/* Each family case answered by CONFIG as known: the wrong ones. */
static int wrong_answers(FcConfig *config) {
    char out[256];
    int wrong = 0;
    for (size_t i = 0; i < sizeof family_cases / sizeof family_cases[0]; i++) {
        const struct family_case *c = &family_cases[i];
        match_family_style(config, c->family, c->weight, c->width, c->slant, out, sizeof out);
        wrong += strcmp(out, c->expected) != 0;
    }
    return wrong;
}

#ifndef HOSTILE_CACHES
#define HOSTILE_CACHES 120
#endif
#define CACHE_FILES 4 /* fonts, fonts/mono, fonts/sans, fonts/serif */

static int cache_files(char names[CACHE_FILES][300]) {
    DIR *dir = opendir("writable/cache");
    int count = 0;
    struct dirent *entry;
    while (dir && (entry = readdir(dir))) {
        /* This release's own cache files (it writes the older formats
         * too, 9 to 11, for older readers; it reads its own first). */
        size_t length = strlen(entry->d_name);
        if (length < 9 || strcmp(entry->d_name + length - 9, ".cache-12") != 0)
            continue;
        if (count < CACHE_FILES)
            snprintf(names[count], 300, "writable/cache/%s", entry->d_name);
        count++;
    }
    if (dir)
        closedir(dir);
    return count;
}

/* Whether the cache file NAME is taken by Fontconfig's checks. */
static int cache_loads(const char *name) {
    char path[1300];
    snprintf(path, sizeof path, "%s/%s", cwd, name);
    FcCache *cache = FcDirCacheLoadFile((const FcChar8 *)path, NULL);
    if (cache)
        FcDirCacheUnload(cache);
    return cache != NULL;
}

/* The heads of a cache's structures, as fcint.h lays them out for this
 * release (the cache's magic and version are checked before use). */
struct cache_head {
    unsigned int magic;
    int version;
    intptr_t size, dir, dirs;
    int dirs_count, pad1;
    intptr_t set;
    uint32_t checksum, checksum_hi;
    int64_t checksum_nano, fc_version;
};
struct set_head {
    int nfont, sfont;
    intptr_t fonts; /* an offset from this set, its lowest bit set; so
                       are the array's, each from the set too */
};
struct pattern_head {
    int num, size;
    intptr_t elts_offset; /* an offset from this pattern */
};
struct pattern_elt {
    int object;
    intptr_t values;
};

/* Each change the patch's checks refuse, made to a cache that is right
 * in every other way: the number of changed caches that loaded (none
 * should); -1 if the cache's layout is not the one expected. */
static int targeted_caches(const char *name, const unsigned char *good, size_t size) {
    struct cache_head head;
    if (size < sizeof head)
        return -1;
    memcpy(&head, good, sizeof head);
    if (head.magic != 0xFC02FC04u || head.version != 12 || head.size != (intptr_t)size || head.set <= 0 ||
        (size_t)head.set > size - sizeof(struct set_head))
        return -1;
    struct set_head set;
    memcpy(&set, good + head.set, sizeof set);
    size_t fonts = (size_t)head.set + (size_t)(set.fonts & ~(intptr_t)1);
    if (set.nfont < 1 || !(set.fonts & 1) || fonts > size - sizeof(intptr_t))
        return -1;
    intptr_t first;
    memcpy(&first, good + fonts, sizeof first);
    size_t pattern = (size_t)head.set + (size_t)(first & ~(intptr_t)1); /* from the set (FcFontSetFont) */
    if (!(first & 1) || pattern > size - sizeof(struct pattern_head))
        return -1;
    struct pattern_head ph;
    memcpy(&ph, good + pattern, sizeof ph);
    size_t elts = pattern + (size_t)ph.elts_offset;
    if (ph.num < 2 || elts > size - 2 * sizeof(struct pattern_elt))
        return -1;
    /* Room for the misaligned case: the font set's array copied whole
     * to the end, at 4 bytes past a multiple of 8. Its entries are
     * offsets from the set, not from the array, so the copy is right in
     * every way but its alignment: upstream takes it (and reads it
     * misaligned); only the patch's check refuses it. */
    size_t array = (size_t)set.nfont * sizeof(intptr_t);
    if (array > size - fonts)
        return -1;
    size_t moved_at = ((size + 7) & ~(size_t)7) + 4;
    size_t grown = moved_at + array;
    unsigned char *copy = calloc(1, grown);
    if (!copy)
        return -1;
    int loaded = 0;
    for (int change = 0; change < 4; change++) {
        size_t length = size;
        memcpy(copy, good, size);
        struct pattern_elt e[2];
        memcpy(e, copy + elts, sizeof e);
        intptr_t moved;
        switch (change) {
        case 0: { /* the font set's array, the copy at the end */
            memcpy(copy + moved_at, good + fonts, array);
            moved = (intptr_t)(moved_at - (size_t)head.set) | 1;
            memcpy(copy + head.set + offsetof(struct set_head, fonts), &moved, sizeof moved);
            intptr_t new_size = (intptr_t)grown;
            memcpy(copy + offsetof(struct cache_head, size), &new_size, sizeof new_size);
            length = grown;
            break;
        }
        case 1: /* an object numbered below 1 */
            e[0].object = -1;
            break;
        case 2: /* object 0, FC_INVALID_OBJECT */
            e[0].object = 0;
            break;
        default: { /* the first two objects swapped: falling, not rising */
            int first_object = e[0].object;
            e[0].object = e[1].object;
            e[1].object = first_object;
            break;
        }
        }
        if (change >= 1)
            memcpy(copy + elts, e, sizeof e);
        if (!write_file(name, copy, length)) {
            loaded = -1;
            break;
        }
        loaded += cache_loads(name);
    }
    free(copy);
    if (!write_file(name, good, size))
        return -1;
    return loaded;
}

static void cache(void) {
    /* What every program pays today: the fonts read, no cache. */
    double scan_ms, write_ms, read_ms;
    check(build_with_cache(NULL, &scan_ms, NULL) == FONTS);
    /* A cache directory the program may write (as a system's image
     * build would have): made, written, then read. Not one directly
     * below /: Fontconfig 2.19 cannot make that (FcStrDirname("/cache")
     * is "", not "/"; ports/fontconfig/UPSTREAM), so its parent is
     * made here first. */
    check(mkdir("writable", 0755) == 0);
    FcConfig *config = NULL;
    check(build_with_cache("writable/cache", &write_ms, &config) == FONTS);
    check(config && wrong_answers(config) == 0);
    if (config)
        FcConfigDestroy(config);
    char names[CACHE_FILES][300];
    /* One cache file of this release's format each for fonts/,
     * fonts/mono, fonts/sans and fonts/serif (none for the rejected
     * fonts/fontconfig). */
    check(cache_files(names) == CACHE_FILES);
    config = NULL;
    check(build_with_cache("writable/cache", &read_ms, &config) == FONTS);
    check(config && wrong_answers(config) == 0);
    if (config)
        FcConfigDestroy(config);
    /* Each cache file taken whole by the checks Fontconfig makes of a
     * cache it maps (FcCacheOffsetsValid, which the patch makes refuse
     * a misaligned structure or bad objects): none refused for being
     * right. Read straight from the file, no configuration holding it
     * (one that did would hand back its own mapping, unchecked). */
    char names_now[CACHE_FILES][300];
    int loaded = 0;
    if (cache_files(names_now) == CACHE_FILES)
        for (int f = 0; f < CACHE_FILES; f++)
            loaded += cache_loads(names_now[f]);
    check(loaded == CACHE_FILES);
    printf("fontconfig-test: %d fonts read in %.0f ms; with a cache written %.0f ms, read %.0f ms\n", FONTS, scan_ms,
           write_ms, read_ms);
    if (cache_files(names) != CACHE_FILES)
        return;
    /* Hostile caches: each of the four files changed (bytes flipped
     * in its head or anywhere, cut short, grown), then the fonts found
     * through it. Fontconfig checks a cache's structure (offsets within
     * the file, types) but not its contents: a broken one is read again
     * from the fonts, but a changed string or number in one that still
     * holds together is taken as it is - why no program may write the
     * cache another reads (ports/fontconfig/UPSTREAM). So: every round
     * must end with a configuration (no crash, no failure), and how many
     * still gave every font and answer is reported, not pinned (a cache
     * holds the disk's times, so which bytes a change hits differs from
     * boot to boot). */
    unsigned char *saved[CACHE_FILES];
    size_t sizes[CACHE_FILES];
    for (int f = 0; f < CACHE_FILES; f++) {
        saved[f] = read_file(names[f], &sizes[f]);
        check(saved[f] != NULL && sizes[f] > 64);
        if (!saved[f])
            return;
    }
    int right = 0, built = 0;
    for (int round = 0; round < HOSTILE_CACHES; round++) {
        int f = round % CACHE_FILES;
        size_t n = sizes[f];
        unsigned char *copy = malloc(n + 4096);
        if (!copy)
            break;
        memcpy(copy, saved[f], n);
        switch ((round / CACHE_FILES) % 4) {
        case 0:
            for (int k = 0; k < 1 + (int)(next_random() % 8); k++)
                copy[next_random() % (n < 256 ? n : 256)] = (unsigned char)next_random();
            break;
        case 1:
            for (int k = 0; k < 1 + (int)(next_random() % 32); k++)
                copy[next_random() % n] = (unsigned char)next_random();
            break;
        case 2:
            n = next_random() % n;
            break;
        default:
            for (int k = 0; k < 4096; k++)
                copy[n + (size_t)k] = (unsigned char)next_random();
            n += 4096;
            break;
        }
        check(write_file(names[f], copy, n));
        free(copy);
        double ms;
        config = NULL;
        int fonts = build_with_cache("writable/cache", &ms, &config);
        built += fonts >= 0;
        right += fonts == FONTS && config && wrong_answers(config) == 0;
        if (config)
            FcConfigDestroy(config);
        /* Back as it was, for the next round (Fontconfig may have
         * written it again itself). */
        for (int g = 0; g < CACHE_FILES; g++)
            check(write_file(names[g], saved[g], sizes[g]));
    }
    printf("fontconfig-test: %d hostile caches, all %d built, %d gave every font and every answer\n", HOSTILE_CACHES, built,
           right);
    check(built == HOSTILE_CACHES);
    /* Changes the patch's checks refuse, each alone in a cache right
     * in every other way: the font array moved off its alignment,
     * objects below 1 or out of order (upstream took the last three, the first of them a crash
     * waiting in FcObjectToMatcher). Each file loads again afterwards. */
    int targeted_loaded = 0, layouts = 0, reloaded = 0;
    for (int f = 0; f < CACHE_FILES; f++) {
        int n = targeted_caches(names[f], saved[f], sizes[f]);
        layouts += n >= 0;
        targeted_loaded += n > 0 ? n : 0;
        reloaded += cache_loads(names[f]);
    }
    check(layouts == CACHE_FILES && targeted_loaded == 0 && reloaded == CACHE_FILES);
    for (int f = 0; f < CACHE_FILES; f++)
        free(saved[f]);
}

/* ---- hostile configurations ---- */

/* A configuration of its own, parsed from memory: whether it was taken,
 * and that a configuration made after it still answers. */
static int parse_alone(const char *text) {
    FcConfig *config = FcConfigCreate();
    if (!config)
        return -1;
    /* With complain set: without it, Fontconfig answers yes whatever. */
    int ok = FcConfigParseAndLoadFromMemory(config, (const FcChar8 *)text, FcTrue) ? 1 : 0;
    FcConfigDestroy(config);
    return ok;
}

static char *repeat(const char *head, const char *unit, int times, const char *tail) {
    size_t length = strlen(head) + strlen(unit) * (size_t)times + strlen(tail) + 1;
    char *out = malloc(length);
    if (!out)
        return NULL;
    strcpy(out, head);
    char *o = out + strlen(out);
    for (int i = 0; i < times; i++) {
        strcpy(o, unit);
        o += strlen(unit);
    }
    strcpy(o, tail);
    return out;
}

static void hostile_configurations(void) {
    /* Taken: the shipped file. Refused: each of these. */
    check(parse_alone(shipped_here) == 1);
    static const char *refused[] = {
        "",
        "<fontconfig>",
        "<fontconfig><dir>/fonts</dir>",
        "<fontconfig></fontconfi>",
        "<?xml version=\"1.0\"?><fontconfig><match><edit name=\"family\"><string>x</edit></match></fontconfig>",
        "\xff\xfe<fontconfig/>",
        "<fontconfig><dir>\xc3\x28</dir></fontconfig>",
        /* The billion laughs: expat stops it. */
        ("<?xml version=\"1.0\"?><!DOCTYPE fontconfig [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;\">"
        "<!ENTITY c \"&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;\"><!ENTITY d \"&c;&c;&c;&c;&c;&c;&c;&c;&c;&c;\">"
        "<!ENTITY e \"&d;&d;&d;&d;&d;&d;&d;&d;&d;&d;\"><!ENTITY f \"&e;&e;&e;&e;&e;&e;&e;&e;&e;&e;\">"
        "<!ENTITY g \"&f;&f;&f;&f;&f;&f;&f;&f;&f;&f;\"><!ENTITY h \"&g;&g;&g;&g;&g;&g;&g;&g;&g;&g;\">"
        "<!ENTITY i \"&h;&h;&h;&h;&h;&h;&h;&h;&h;&h;\">]><fontconfig><dir>&i;</dir></fontconfig>"),
        /* An entity loop. */
        "<!DOCTYPE fontconfig [<!ENTITY a \"&b;\"><!ENTITY b \"&a;\">]><fontconfig><dir>&a;</dir></fontconfig>",
        /* An undefined entity. */
        "<fontconfig><dir>&nothing;</dir></fontconfig>",
        /* The wrong document type. */
        "<!DOCTYPE other><fontconfig/>",
        /* An include that must be there and is not. */
        "<fontconfig><include ignore_missing=\"no\">/nonexistent/fonts.conf</include></fontconfig>",
        /* A value of the wrong type for its object. */
        ("<fontconfig><selectfont><acceptfont><pattern><patelt name=\"weight\"><string>x</string></patelt></pattern>"
         "</acceptfont></selectfont></fontconfig>"),
    };
    int refused_count = 0;
    for (size_t i = 0; i < sizeof refused / sizeof refused[0]; i++) {
        int got = parse_alone(refused[i]);
        refused_count += got == 0;
        if (got != 0)
            printf("fontconfig-test: hostile configuration %zu was taken\n", i);
    }
    check(refused_count == (int)(sizeof refused / sizeof refused[0]));
    /* Taken, with a warning, and the bad rule left out. */
    static const char *warned[] = {
        "<fontconfig><match><edit name=\"pixelsize\"><divide><string>a</string></divide></edit></match></fontconfig>",
        "<fontconfig><match><test name=\"family\" compare=\"nonsense\"><string>a</string></test></match></fontconfig>",
        "<fontconfig><match target=\"nowhere\"/></fontconfig>",
        "<fontconfig><match><edit name=\"family\" mode=\"sideways\"><string>a</string></edit></match></fontconfig>",
        "<fontconfig><match><edit name=\"matrix\"><matrix><double>1</double></matrix></edit></match></fontconfig>",
    };
    int warned_count = 0;
    for (size_t i = 0; i < sizeof warned / sizeof warned[0]; i++)
        warned_count += parse_alone(warned[i]) == 1;
    check(warned_count == (int)(sizeof warned / sizeof warned[0]));

    /* An external entity is never read: here a file that exists, whose
     * text would be a font directory; the reference is refused. */
    check(write_file("secret.txt", "/secret-directory", 17));
    {
        FcConfig *config = FcConfigCreate();
        char text[1500];
        snprintf(text, sizeof text,
                 "<!DOCTYPE fontconfig [<!ENTITY x SYSTEM \"file://%s/secret.txt\">]><fontconfig><dir>&x;</dir></fontconfig>",
                 cwd);
        FcConfigParseAndLoadFromMemory(config, (const FcChar8 *)text, FcFalse);
        FcStrList *dirs = FcConfigGetFontDirs(config);
        int secret = 0;
        FcChar8 *dir;
        while (dirs && (dir = FcStrListNext(dirs)))
            secret += strstr((const char *)dir, "secret-directory") != NULL;
        FcStrListDone(dirs);
        check(secret == 0);
        FcConfigDestroy(config);
    }

    /* Includes: of itself (loaded once), of each other, of a directory
     * holding itself. */
    {
        char text[1500];
        snprintf(text, sizeof text, "<fontconfig><include>%s/loop-a.conf</include><dir>/a</dir></fontconfig>", cwd);
        check(write_file("loop-a.conf", text, strlen(text)));
        snprintf(text, sizeof text, "<fontconfig><include>%s/loop-a.conf</include><dir>/b</dir></fontconfig>", cwd);
        check(write_file("loop-b.conf", text, strlen(text)));
        check(mkdir("loop.d", 0755) == 0 || errno == EEXIST);
        snprintf(text, sizeof text, "<fontconfig><include>%s/loop.d</include><dir>/c</dir></fontconfig>", cwd);
        check(write_file("loop.d/10-loop.conf", text, strlen(text)));
        const char *files[] = {"loop-a.conf", "loop-b.conf", "loop.d/10-loop.conf"};
        /* Each file read once, however it is reached again: a, a's and
         * b's, the directory's file's. */
        static const int include_counts[] = {1, 2, 1};
        for (int i = 0; i < 3; i++) {
            char path[1200];
            snprintf(path, sizeof path, "%s/%s", cwd, files[i]);
            FcConfig *config = FcConfigCreate();
            FcConfigParseAndLoad(config, (const FcChar8 *)path, FcFalse);
            FcStrList *dirs = FcConfigGetFontDirs(config);
            int count = 0;
            while (dirs && FcStrListNext(dirs))
                count++;
            FcStrListDone(dirs);
            printf("fontconfig-test: include loop %d: %d directories\n", i, count);
            check(count == include_counts[i]);
            FcConfigDestroy(config);
        }
    }

    /* Deep nesting and size. */
    char *deep = repeat("<fontconfig><match><edit name=\"family\">", "<plus>", 100000, "");
    check(deep != NULL);
    if (deep) {
        check(parse_alone(deep) == 0);
        free(deep);
    }
    char *nested = repeat("<fontconfig><match><edit name=\"pixelsize\">", "<plus><int>1</int>", 2000, "<int>1</int>");
    if (nested) {
        char *closed = repeat(nested, "</plus>", 2000, "</edit></match></fontconfig>");
        check(closed != NULL && parse_alone(closed) == 1);
        free(closed);
        free(nested);
    }
    char *long_dir = repeat("<fontconfig><dir>/", "x", 1 << 20, "</dir></fontconfig>");
    check(long_dir != NULL && parse_alone(long_dir) == 1);
    free(long_dir);
    char *many = repeat("<fontconfig>", "<alias><family>a</family><prefer><family>b</family></prefer></alias>", 20000,
                        "</fontconfig>");
    check(many != NULL && parse_alone(many) == 1);
    free(many);
    /* Numbers out of range, and odd ones: taken or refused, either is
     * right; parsed without a crash (nothing to check but that). */
    parse_alone("<fontconfig><config><rescan><int>99999999999999999999999</int></rescan></config></fontconfig>");
    parse_alone("<fontconfig><match><edit name=\"pixelsize\"><double>1e999</double></edit></match></fontconfig>");
    parse_alone("<fontconfig><match><edit name=\"pixelsize\"><double>nan</double></edit></match></fontconfig>");
    /* A configuration with a broken rule still answers what it can. */
    {
        FcConfig *config = FcConfigCreate();
        char text[1500];
        snprintf(text, sizeof text,
                 "<fontconfig><dir>%s/fonts/sans</dir><match><edit name=\"family\"><string>x</edit></match></fontconfig>", cwd);
        FcConfigParseAndLoadFromMemory(config, (const FcChar8 *)text, FcFalse);
        check(FcConfigBuildFonts(config));
        FcFontSet *set = FcConfigGetFonts(config, FcSetSystem);
        check(set && set->nfont == 4);
        FcConfigDestroy(config);
    }

    /* 600 changed copies of the shipped file: bytes flipped, cut short,
     * a span repeated; each parsed and built into a configuration, the
     * outcome counted (pinned: the same on both machines). */
    size_t length = strlen(shipped_here);
    char *copy = malloc(length * 2 + 1);
    int taken = 0;
    for (int round = 0; copy && round < 600; round++) {
        size_t n = length;
        memcpy(copy, shipped_here, length + 1);
        switch (round % 3) {
        case 0:
            for (int k = 0; k < 1 + (int)(next_random() % 8); k++)
                copy[next_random() % n] = (char)(next_random() & 0xff);
            break;
        case 1:
            n = next_random() % n;
            copy[n] = 0;
            break;
        default: {
            size_t at = next_random() % n, span = next_random() % 200;
            if (at + span > n)
                span = n - at;
            memmove(copy + at + span, copy + at, n - at + 1);
            n += span;
            break;
        }
        }
        copy[n] = 0;
        FcConfig *config = FcConfigCreate();
        if (FcConfigParseAndLoadFromMemory(config, (const FcChar8 *)copy, FcTrue)) {
            taken++;
            FcPattern *pattern = FcNameParse((const FcChar8 *)"monospace:bold");
            FcConfigSubstitute(config, pattern, FcMatchPattern);
            FcDefaultSubstitute(pattern);
            FcPatternDestroy(pattern);
        }
        FcConfigDestroy(config);
    }
    free(copy);
    printf("fontconfig-test: 600 changed configurations, %d taken\n", taken);
    check(taken == TAKEN_CONFIGURATIONS);
    /* And the configuration in use still answers. */
    char out[256];
    FcConfig *config = FcConfigReference(NULL);
    match_family_style(config, "serif", 400, 5, UPRIGHT, out, sizeof out);
    check(strcmp(out, "DejaVuSerif.ttf#0") == 0);
    FcConfigDestroy(config);
}

/* ---- hostile fonts ---- */

static int query_memory(FT_Library library, const unsigned char *data, size_t size, int *glyphs) {
    FT_Face face;
    if (FT_New_Memory_Face(library, data, (FT_Long)size, 0, &face) != 0)
        return 0;
    FcPattern *pattern = FcFreeTypeQueryFace(face, (const FcChar8 *)"memory", 0, NULL);
    int ok = pattern != NULL;
    if (pattern) {
        FcCharSet *set;
        if (FcPatternGetCharSet(pattern, FC_CHARSET, 0, &set) == FcResultMatch)
            *glyphs += (int)FcCharSetCount(set) > 0;
        FcChar8 *unparsed = FcNameUnparse(pattern);
        free(unparsed);
        FcPatternDestroy(pattern);
    }
    FT_Done_Face(face);
    return ok;
}

static void hostile_fonts(void) {
    /* Upstream's odd fonts, each queried. */
    static const struct {
        const char *file;
        int fonts;
        const char *family;
    } odd[] = {
        {"upstream/no_family_name.ttf", 1, NULL},
        {"upstream/no_family_name_serif.ttf", 1, NULL},
        {"upstream/bitmap_only.ttf", 1, NULL},
        {"upstream/broken_cff_major.otf", 0, NULL},
    };
    for (size_t i = 0; i < sizeof odd / sizeof odd[0]; i++) {
        int count = -1;
        FcBlanks *blanks = NULL;
        FcPattern *pattern = FcFreeTypeQuery((const FcChar8 *)odd[i].file, 0, blanks, &count);
        check((pattern != NULL) == (odd[i].fonts == 1));
        if (pattern) {
            /* A font without a family is named after its file. */
            FcChar8 *family;
            check(FcPatternGetString(pattern, FC_FAMILY, 0, &family) == FcResultMatch && family[0]);
            FcPatternDestroy(pattern);
        }
    }

    FT_Library library;
    check(FT_Init_FreeType(&library) == 0);
    size_t size = 0;
    unsigned char *font = read_file("fonts/sans/DejaVuSans.ttf", &size);
    check(font != NULL && size > 100000);
    if (!font)
        return;
    int glyphs = 0;
    check(query_memory(library, font, size, &glyphs) == 1 && glyphs == 1);
    /* Cut at 400 places, and 600 copies with bytes changed (in the
     * first 4 KiB, where the tables' directory and heads are, and
     * anywhere): each queried, never more; the counts pinned. */
    unsigned char *copy = malloc(size);
    int queried = 0;
    glyphs = 0;
    for (int round = 0; copy && round < 1000; round++) {
        size_t n = size;
        memcpy(copy, font, size);
        if (round < 400) {
            n = next_random() % size;
        } else {
            for (int k = 0; k < 1 + (int)(next_random() % 16); k++) {
                size_t at = round % 2 ? next_random() % 4096 : next_random() % size;
                copy[at] = (unsigned char)next_random();
            }
        }
        queried += query_memory(library, copy, n, &glyphs);
    }
    printf("fontconfig-test: 1000 changed fonts, %d queried, %d with characters\n", queried, glyphs);
    check(queried == QUERIED_FONTS && glyphs == FONTS_WITH_CHARACTERS);
    /* Changed copies on disk, scanned as an application's directory
     * (of the Thai font, 18 KiB: the disk's room is small). */
    free(font);
    font = read_file("fonts/NotoSansThai-Regular.ttf", &size);
    check(font != NULL && size > 4096);
    if (!font) {
        free(copy);
        FT_Done_FreeType(library);
        return;
    }
    free(copy);
    copy = malloc(size);
    check(copy != NULL);
    if (!copy) {
        free(font);
        FT_Done_FreeType(library);
        return;
    }
    check(mkdir("hostile", 0755) == 0 || errno == EEXIST);
    for (int i = 0; i < 40; i++) {
        size_t n = size;
        memcpy(copy, font, size);
        if (i % 2)
            n = next_random() % size;
        else
            for (int k = 0; k < 8; k++)
                copy[next_random() % 4096] = (unsigned char)next_random();
        char path[64];
        snprintf(path, sizeof path, "hostile/font-%02d.ttf", i);
        check(write_file(path, copy, n));
    }
    check(write_file("hostile/empty.ttf", "", 0));
    check(write_file("hostile/not-a-font.ttf", "<fontconfig/>", 13));
    FcConfig *config = FcConfigCreate();
    char dir[1200];
    snprintf(dir, sizeof dir, "%s/hostile", cwd);
    check(FcConfigAppFontAddDir(config, (const FcChar8 *)dir));
    FcFontSet *set = FcConfigGetFonts(config, FcSetApplication);
    int scanned = set ? set->nfont : 0;
    printf("fontconfig-test: 42 hostile files scanned, %d fonts\n", scanned);
    check(scanned == SCANNED_FONTS);
    FcConfigDestroy(config);
    free(copy);
    free(font);
    FT_Done_FreeType(library);
}

/* ---- threads ---- */

#define THREAD_ROUNDS 25

struct worker {
    int wrong;
};

static void *worker(void *argument) {
    struct worker *w = argument;
    char out[256];
    for (int round = 0; round < THREAD_ROUNDS; round++) {
        FcConfig *config = FcConfigReference(NULL);
        for (size_t i = (size_t)round % 3; i < sizeof family_cases / sizeof family_cases[0]; i += 3) {
            const struct family_case *c = &family_cases[i];
            match_family_style(config, c->family, c->weight, c->width, c->slant, out, sizeof out);
            w->wrong += strcmp(out, c->expected) != 0;
        }
        const struct fallback_case *f = &fallback_cases[(size_t)round % (sizeof fallback_cases / sizeof fallback_cases[0])];
        fallback(config, f->locale, f->characters, f->count, out, sizeof out);
        w->wrong += strcmp(out, f->expected) != 0;
        FcConfigDestroy(config);
    }
    return NULL;
}

static void threads(void) {
    pthread_t thread[4];
    static struct worker work[4];
    int started[4], count = 0, wrong = 0;
    for (int i = 0; i < 4; i++) {
        memset(&work[i], 0, sizeof work[i]);
        started[i] = pthread_create(&thread[i], NULL, worker, &work[i]) == 0;
        count += started[i];
    }
    check(count == 4);
    for (int i = 0; i < 4; i++)
        if (started[i]) {
            pthread_join(thread[i], NULL);
            wrong += work[i].wrong;
        }
    printf("fontconfig-test: four threads, %d rounds each, %d answers wrong\n", THREAD_ROUNDS, wrong);
    check(wrong == 0);
}

/* ---- upstream's tests ---- */

/* Their mains, renamed: some take no arguments, the others argc and argv. */
#define UPSTREAM_PLAIN(X)                                                                                            \
    X(name_parse) X(bz131804) X(bz1744377) X(issue180) X(family_matching) X(charset_merge) X(issue77)                \
        X(versioned_conf) X(ptrlist) X(fcstr) X(rwlock) X(foundry)
#define UPSTREAM_ARGS(X)                                                                                             \
    X(bz96676) X(pthread) X(crbug1004254) X(mt_fccfg) X(mt_fontsort_race) X(mt_fontmatch_race) X(mt_fontlist_race) \
        X(mt_appfontclear_race)
#define DECLARE_PLAIN(name) int fontconfig_##name##_main(void);
#define DECLARE_ARGS(name) int fontconfig_##name##_main(int, char **);
UPSTREAM_PLAIN(DECLARE_PLAIN)
UPSTREAM_ARGS(DECLARE_ARGS)

static int upstream_ran, upstream_passed;

static void upstream_result(const char *name, int status) {
    if (status != 0)
        printf("fontconfig-test: upstream's test-%s gave %d\n", name, status);
    upstream_ran++;
    upstream_passed += status == 0;
}

static void upstream(void) {
#define RUN_PLAIN(name) upstream_result(#name, fontconfig_##name##_main());
#define RUN_ARGS(name)                                                                                               \
    {                                                                                                                \
        char *argv[] = {(char *)#name, NULL};                                                                        \
        upstream_result(#name, fontconfig_##name##_main(1, argv));                                                   \
    }
    UPSTREAM_PLAIN(RUN_PLAIN)
    UPSTREAM_ARGS(RUN_ARGS)
    printf("fontconfig-test: upstream's tests, %d of %d passed\n", upstream_passed, upstream_ran);
    check(upstream_ran == 20 && upstream_passed == 20);
}

int main(void) {
    port_start();
    check(getcwd(cwd, sizeof cwd) != NULL);
    /* Paths are made as cwd + "/" + name: in / (where TheTaaJ runs
     * this program), the prefix is empty, so that no path starts "//",
     * which Fontconfig would make "/". */
    if (strcmp(cwd, "/") == 0)
        cwd[0] = 0;
    configuration();
    patched_init();
    families();
    cache();
    hostile_configurations();
    hostile_fonts();
    threads();
    upstream();
    FcFini();
    return port_done();
}
