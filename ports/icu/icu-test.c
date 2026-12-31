/* icu-test.c - ICU on TheTaaJ (ports/icu, webkit-1), run in a boot by
 * tools/port-boot-test.sh with the files and nothing else, beside
 * icudt79l.dat (the data file tools/build-icu.sh makes on the host, every
 * locale, ports/icu/data-filter.json):
 *
 *   - the library is the one built: its version and Unicode version, and
 *     the properties, case mapping and NFC compiled into it, before any
 *     data is there;
 *   - the data file, mapped read-only and given to udata_setCommonData,
 *     as WebKit's processes will: the data and time zone directories set
 *     empty first, whatever ICU_DATA and ICU_TIMEZONE_FILES_DIR say (ICU
 *     would otherwise map more data from there); what is not ICU data
 *     is refused;
 *     a data file put beside the program is read by default and refused
 *     once file access is off (UDATA_NO_FILES), which the rest runs
 *     under; what the filter left out (transliteration, character names,
 *     StringPrep) is not there;
 *   - locales: tags, likely subtags, canonical names;
 *   - collation (WebKit's sorting and Intl.Collator): English, Canadian
 *     French's backward accents, German and Swedish, the phonebook
 *     order, Chinese pinyin and stroke orders, numeric order, strengths,
 *     a sort key's bytes, and find-in-page's search (usearch);
 *   - breaking (line breaking, word selection, Intl.Segmenter):
 *     characters, words, lines (Japanese strict and loose), sentences
 *     with and without English's suppressions, and the dictionaries:
 *     Thai, Lao, Khmer, Burmese, Chinese and Japanese;
 *   - normalization (all four forms and case folding), with canonical
 *     reordering of a long run of marks, and IDNA (UTS 46, as WebKit's
 *     URL parser opens it): Unicode names to Punycode and back, and each
 *     error it must find;
 *   - formats, as Intl gives them: dates in English, German, Japanese,
 *     Hebrew and Japanese calendars, Thai's Buddhist year and two time
 *     zones; numbers in six locales (grouping, digits, currencies,
 *     compact, units, spell-out, parsing); plural rules, lists, relative
 *     times and display names;
 *   - every converter WebKit opens (TextCodecICU and EncodingTables),
 *     each way, with known bytes; the tables WebKit's own CJK decoders
 *     are built from at run time (JIS X 0208 and 0212, Big5, EUC-KR,
 *     GB18030), with the exact counts WebKit stops on and their hashes;
 *     the algorithmic ones; malformed UTF-8
 *     replaced or stopped at; converters the filter left out refused;
 *     charset detection;
 *   - hostile input: bad collation and break rules, labels and names too
 *     long, random bytes through every converter (the output always
 *     well-formed, and the same on every machine), long runs of text;
 *   - four threads collating, formatting and breaking at once, giving
 *     what one thread gives;
 *   - every allocation goes through a counting allocator
 *     (u_setMemoryFunctions): nothing is left after u_cleanup.
 *
 * The known answers are ICU 79.1's with this data, worked out on the host
 * from the same release (tools/build-icu.sh's host build), under
 * AddressSanitizer and UBSan: built with -DICU_TEST_HOST there, which
 * leaves out the checks of TheTaaJ's own defaults. */
#define _POSIX_C_SOURCE 200809L /* setenv, on the host */
#define PORT_TEST "icu-test"
#include "port-test.h"

#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

#include <unicode/ubrk.h>
#include <unicode/uclean.h>
#include <unicode/ucal.h>
#include <unicode/uchar.h>
#include <unicode/ucnv.h>
#include <unicode/ucol.h>
#include <unicode/ucsdet.h>
#include <unicode/udat.h>
#include <unicode/udata.h>
#include <unicode/udatpg.h>
#include <unicode/uidna.h>
#include <unicode/uldnames.h>
#include <unicode/ulistformatter.h>
#include <unicode/uloc.h>
#include <unicode/umachine.h>
#include <unicode/putil.h>
#include <unicode/unorm2.h>
#include <unicode/unum.h>
#include <unicode/unumberformatter.h>
#include <unicode/upluralrules.h>
#include <unicode/ureldatefmt.h>
#include <unicode/ures.h>
#include <unicode/uscript.h>
#include <unicode/usearch.h>
#include <unicode/usprep.h>
#include <unicode/ustring.h>
#include <unicode/uversion.h>

#define DATA_FILE U_ICUDATA_NAME ".dat"

/* ---- the counting allocator ---- */

/* Each block carries its size in front, and whether it was made during
 * u_cleanup: 16 bytes, so that what ICU gets keeps malloc's alignment.
 * Atomic: the threads' part allocates at once.
 *
 * u_cleanup itself makes 5 blocks that it then loses (ICU 79.1: flushing
 * the cached DateFormatSymbols asks for the root locale, after the
 * locale cache's own cleanup has run, which makes the cache again with
 * nothing left to free it). Those are counted apart: WebKit never calls
 * u_cleanup, and everything else must be freed. */
#define HEAD 16
static long blocks_live, blocks_peak, bytes_live, cleanup_live;
static int in_cleanup;

static void *count_alloc(const void *context, size_t size) {
    (void)context;
    unsigned char *block = malloc(HEAD + size);
    if (!block)
        return NULL;
    memcpy(block, &size, sizeof size);
    block[sizeof size] = (unsigned char)in_cleanup;
    if (in_cleanup) {
        cleanup_live++;
        return block + HEAD;
    }
    long live = __atomic_add_fetch(&blocks_live, 1, __ATOMIC_RELAXED);
    __atomic_add_fetch(&bytes_live, (long)size, __ATOMIC_RELAXED);
    long peak = __atomic_load_n(&blocks_peak, __ATOMIC_RELAXED);
    while (live > peak && !__atomic_compare_exchange_n(&blocks_peak, &peak, live, 1, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) {
    }
    return block + HEAD;
}

static void count_free(const void *context, void *memory) {
    (void)context;
    if (!memory)
        return;
    unsigned char *block = (unsigned char *)memory - HEAD;
    size_t size;
    memcpy(&size, block, sizeof size);
    if (block[sizeof size]) {
        cleanup_live--;
        free(block);
        return;
    }
    __atomic_sub_fetch(&blocks_live, 1, __ATOMIC_RELAXED);
    __atomic_sub_fetch(&bytes_live, (long)size, __ATOMIC_RELAXED);
    free(block);
}

static void *count_realloc(const void *context, void *memory, size_t size) {
    if (!memory)
        return count_alloc(context, size);
    unsigned char *block = (unsigned char *)memory - HEAD;
    size_t old;
    memcpy(&old, block, sizeof old);
    unsigned char *moved = realloc(block, HEAD + size);
    if (!moved)
        return NULL;
    memcpy(moved, &size, sizeof size);
    if (!moved[sizeof size])
        __atomic_add_fetch(&bytes_live, (long)size - (long)old, __ATOMIC_RELAXED);
    return moved + HEAD;
}

/* ---- strings ---- */

/* UTF-8 to UTF-16, into one of a few rotating buffers (each thread's
 * own). */
static const UChar *u16(const char *text, int32_t *length) {
    static _Thread_local UChar buffers[4][4096];
    static _Thread_local int next;
    UChar *buffer = buffers[next++ % 4];
    UErrorCode error = U_ZERO_ERROR;
    int32_t n = 0;
    u_strFromUTF8(buffer, 4096, &n, text, -1, &error);
    if (U_FAILURE(error) || n >= 4096) {
        printf("icu-test: u16 failed on \"%s\"\n", text);
        n = 0;
        buffer[0] = 0;
    }
    if (length)
        *length = n;
    return buffer;
}
#define U(text) u16((text), NULL)

/* What was got, printed as a C string: ASCII as it is, everything else
 * as \u escapes, so a mismatch shows exactly what to expect. */
static void show(const char *what, const UChar *text, int32_t length) {
    printf("icu-test: %s: \"", what);
    for (int32_t i = 0; i < length;) {
        UChar32 c;
        U16_NEXT(text, i, length, c);
        if (c == '"' || c == '\\')
            printf("\\%c", (char)c);
        else if (c >= 0x20 && c < 0x7f)
            putchar((char)c);
        else if (c < 0x10000)
            printf("\\u%04X", (unsigned)c);
        else
            printf("\\U%08X", (unsigned)c);
    }
    printf("\"\n");
}

/* Whether UTF-16 text is the UTF-8 expected, saying what it was if not. */
static int same(const char *what, const UChar *got, int32_t length, const char *expected) {
    int32_t n;
    const UChar *want = u16(expected, &n);
    if (length == n && u_strncmp(got, want, n) == 0)
        return 1;
    show(what, got, length);
    return 0;
}

/* FNV-1a over bytes, for the random inputs' outputs. */
static uint64_t fnv(uint64_t hash, const void *data, size_t length) {
    const unsigned char *bytes = data;
    for (size_t i = 0; i < length; i++) {
        hash ^= bytes[i];
        hash *= 0x100000001b3ull;
    }
    return hash;
}

static uint64_t rng_state = 0x9e3779b97f4a7c15ull;
static uint32_t rng(void) {
    rng_state ^= rng_state << 13;
    rng_state ^= rng_state >> 7;
    rng_state ^= rng_state << 17;
    return (uint32_t)(rng_state >> 16);
}

/* ---- 1. built in, before the data ---- */

static void built_in(void) {
    UVersionInfo version;
    u_getVersion(version);
    check(version[0] == 79 && version[1] == 1 && version[2] == 0);
    check(strcmp(U_ICU_VERSION, "79.1") == 0);
    u_getUnicodeVersion(version);
    check(version[0] == 18 && version[1] == 0);
    check(U_CHARSET_IS_UTF8 == 1);
    check(strcmp(ucnv_getDefaultName(), "UTF-8") == 0); /* the library's, not only the header's */
    check(u_charType('A') == U_UPPERCASE_LETTER);
    check(u_charType(0x0E01) == U_OTHER_LETTER);
    check(u_charDirection(0x05D0) == U_RIGHT_TO_LEFT);
    check(u_charDirection(0x0627) == U_RIGHT_TO_LEFT_ARABIC);
    UErrorCode error = U_ZERO_ERROR;
    check(uscript_getScript(0x0E01, &error) == USCRIPT_THAI && U_SUCCESS(error));
    check(uscript_getScript(0x3042, &error) == USCRIPT_HIRAGANA && U_SUCCESS(error));
    check(u_getIntPropertyValue(0x0915, UCHAR_GENERAL_CATEGORY) == U_OTHER_LETTER);
    check(u_getCombiningClass(0x0301) == 230 && u_getCombiningClass(0x0316) == 220);
    check(u_getIntPropertyValue(0x0E40, UCHAR_LINE_BREAK) == U_LB_COMPLEX_CONTEXT);
    UChar upper[16];
    int32_t n = u_strToUpper(upper, 16, U("straße"), -1, "en", &error);
    check(U_SUCCESS(error) && same("upper", upper, n, "STRASSE"));
    n = u_strToUpper(upper, 16, U("istanbul"), -1, "tr", &error);
    check(U_SUCCESS(error) && same("upper tr", upper, n, "\u0130STANBUL"));
    n = u_strFoldCase(upper, 16, U("ΣΑΣ"), -1, U_FOLD_CASE_DEFAULT, &error);
    check(U_SUCCESS(error) && same("fold", upper, n, "σασ"));
    /* NFC is compiled in (norm2_nfc_data.h): no data needed. */
    const UNormalizer2 *nfc = unorm2_getNFCInstance(&error);
    check(nfc != NULL && U_SUCCESS(error));
    n = unorm2_normalize(nfc, U("e\u0301"), -1, upper, 16, &error);
    check(U_SUCCESS(error) && same("nfc", upper, n, "é"));
}

/* ---- 2. the data file ---- */

static const void *data_map;
static size_t data_size;

static void data_file(void) {
    int fd = open(DATA_FILE, O_RDONLY);
    check(fd >= 0);
    if (fd < 0)
        return;
    struct stat st;
    check(fstat(fd, &st) == 0 && st.st_size > 20 * 1000 * 1000);
    data_size = (size_t)st.st_size;
    void *map = mmap(NULL, data_size, PROT_READ, MAP_PRIVATE, fd, 0);
    check(map != MAP_FAILED);
    close(fd);
    if (map == MAP_FAILED)
        return;
    data_map = map;

    /* No directory but the mapping: ICU reads ICU_DATA (a lookup that
     * misses maps more common data from there, whatever the file
     * access) and ICU_TIMEZONE_FILES_DIR (tried for the zone data before
     * the access mode is looked at). Both set here, as a hostile
     * environment would; both made empty, as WebKit's processes are to. */
    check(setenv("ICU_DATA", ".", 1) == 0 && setenv("ICU_TIMEZONE_FILES_DIR", ".", 1) == 0);
    UErrorCode error = U_ZERO_ERROR;
    u_setDataDirectory("");
    u_setTimeZoneFilesDirectory("", &error);
    check(U_SUCCESS(error) && strcmp(u_getDataDirectory(), "") == 0 && strcmp(u_getTimeZoneFilesDirectory(&error), "") == 0);

    /* What is not ICU data is refused, and changes nothing. */
    static uint64_t zeros[64];
    udata_setCommonData(zeros, &error);
    check(U_FAILURE(error));
    static unsigned char header[256];
    memcpy(header, map, sizeof header);
    header[2] ^= 0xff; /* the first magic byte, 0xda */
    error = U_ZERO_ERROR;
    udata_setCommonData(header, &error);
    check(U_FAILURE(error));
    memcpy(header, map, sizeof header);
    header[8] ^= 1; /* big-endian */
    error = U_ZERO_ERROR;
    udata_setCommonData(header, &error);
    check(U_FAILURE(error));

    error = U_ZERO_ERROR;
    udata_setCommonData(map, &error);
    check(error == U_ZERO_ERROR);
    /* The same mapping again is the one already set: nothing changes
     * (ICU warns only when its table of common data is full). */
    error = U_ZERO_ERROR;
    udata_setCommonData(map, &error);
    check(error == U_ZERO_ERROR);

    /* A data file of its own beside the program: read by default... */
    static const unsigned char planted[48] = {
        32, 0, 0xda, 0x27,        /* header size, magic */
        20, 0, 0, 0,              /* UDataInfo: size, reserved */
        0, 0, 2, 0,               /* little-endian, ASCII, 2-byte UChar */
        'T', 'a', 'a', 'J',       /* data format */
        1, 0, 0, 0, 1, 0, 0, 0,   /* format and data versions */
        0, 0, 0, 0, 0, 0, 0, 0,   /* padding to 32 */
        'p', 'l', 'a', 'n', 't', 'e', 'd', 0, 0, 0, 0, 0, 0, 0, 0, 0,
    };
    FILE *file = fopen("planted.tst", "wb");
    check(file != NULL);
    if (file) {
        check(fwrite(planted, 1, sizeof planted, file) == sizeof planted);
        check(fclose(file) == 0);
    }
    error = U_ZERO_ERROR;
    UDataMemory *memory = udata_open("./", "tst", "planted", &error);
    check(memory != NULL && U_SUCCESS(error));
    if (memory) {
        check(memcmp(udata_getMemory(memory), "planted", 8) == 0);
        udata_close(memory);
    }
    /* ...and not once file access is off: the rest runs so, the data
     * file the only data. */
    error = U_ZERO_ERROR;
    udata_setFileAccess(UDATA_NO_FILES, &error);
    check(U_SUCCESS(error));
    error = U_ZERO_ERROR;
    memory = udata_open("./", "tst", "planted", &error);
    check(memory == NULL && U_FAILURE(error));
    check(unlink("planted.tst") == 0);

    /* Left out by the filter. */
    char name[64];
    error = U_ZERO_ERROR;
    int32_t n = u_charName(0x41, U_UNICODE_CHAR_NAME, name, sizeof name, &error);
    check(n == 0 && U_FAILURE(error));
    error = U_ZERO_ERROR;
    UResourceBundle *bundle = ures_open(U_ICUDATA_NAME "-translit", "root", &error);
    check(U_FAILURE(error));
    ures_close(bundle);
    error = U_ZERO_ERROR;
    UStringPrepProfile *profile = usprep_openByType(USPREP_RFC3491_NAMEPREP, &error);
    check(profile == NULL && U_FAILURE(error));
    /* Kept: the emoji properties, from uemoji.icu. */
    check(u_hasBinaryProperty(0x1F600, UCHAR_EMOJI));
    check(!u_hasBinaryProperty('A', UCHAR_EMOJI_PRESENTATION));
    check(u_hasBinaryProperty(0x1F1EF, UCHAR_REGIONAL_INDICATOR));
}

/* ---- 3. locales ---- */

static void locales(void) {
    char id[ULOC_FULLNAME_CAPACITY];
    UErrorCode error = U_ZERO_ERROR;
    uloc_forLanguageTag("zh-Hant-TW", id, sizeof id, NULL, &error);
    check(U_SUCCESS(error) && strcmp(id, "zh_Hant_TW") == 0);
    uloc_addLikelySubtags("zh_TW", id, sizeof id, &error);
    check(U_SUCCESS(error) && strcmp(id, "zh_Hant_TW") == 0);
    uloc_addLikelySubtags("sr", id, sizeof id, &error);
    check(U_SUCCESS(error) && strcmp(id, "sr_Cyrl_RS") == 0);
    uloc_minimizeSubtags("ja_Jpan_JP", id, sizeof id, &error);
    check(U_SUCCESS(error) && strcmp(id, "ja") == 0);
    uloc_canonicalize("de_DE.utf8@collation=phonebook", id, sizeof id, &error);
    check(U_SUCCESS(error) && strcmp(id, "de_DE@collation=phonebook") == 0);
    uloc_toLanguageTag("de_DE@collation=phonebook", id, sizeof id, 1, &error);
    check(U_SUCCESS(error) && strcmp(id, "de-DE-u-co-phonebk") == 0);
    check(uloc_countAvailable() > 700);
#ifndef ICU_TEST_HOST
    /* TheTaaJ's defaults: no LANG, no TZ. */
    check(strcmp(uloc_getDefault(), "en_US_POSIX") == 0);
    UChar zone[64];
    int32_t n = ucal_getDefaultTimeZone(zone, 64, &error);
    check(U_SUCCESS(error) && same("default zone", zone, n, "UTC"));
#endif
}

/* ---- 4. collation ---- */

static int sorted(UCollator *collator, const char *const *words, int count) {
    for (int i = 0; i + 1 < count; i++) {
        int32_t a, b;
        const UChar *x = u16(words[i], &a), *y = u16(words[i + 1], &b);
        if (ucol_strcoll(collator, x, a, y, b) != UCOL_LESS) {
            printf("icu-test: not %s < %s\n", words[i], words[i + 1]);
            return 0;
        }
    }
    return 1;
}

/* A collator for LOCALE: one of its own, or with ROOT_ORDER the root's,
 * as CLDR has it for English and German (ICU says
 * U_USING_DEFAULT_WARNING). */
static UCollator *collator(const char *locale, int root_order) {
    UErrorCode error = U_ZERO_ERROR;
    UCollator *c = ucol_open(locale, &error);
    if (U_FAILURE(error) || (error == U_USING_DEFAULT_WARNING) != root_order) {
        printf("icu-test: ucol_open(%s): %s\n", locale, u_errorName(error));
        ucol_close(c);
        return NULL;
    }
    return c;
}

static void collation(void) {
    UVersionInfo version;
    UErrorCode error = U_ZERO_ERROR;
    UCollator *root = ucol_open("", &error);
    check(root != NULL && U_SUCCESS(error));
    if (!root)
        return;
    ucol_getUCAVersion(root, version);
    check(version[0] == 18 && version[1] == 0);
    UCollator *en = collator("en", 1), *fr_CA = collator("fr_CA", 0), *de = collator("de", 1), *sv = collator("sv", 0),
              *phonebook = collator("de@collation=phonebook", 0), *zh = collator("zh", 0),
              *stroke = collator("zh@collation=stroke", 0), *ja = collator("ja", 0), *th = collator("th", 0);
    check(en && fr_CA && de && sv && phonebook && zh && stroke && ja && th);
    if (!(en && fr_CA && de && sv && phonebook && zh && stroke && ja && th)) {
        UCollator *all[] = {en, fr_CA, de, sv, phonebook, zh, stroke, ja, th, root};
        for (size_t i = 0; i < sizeof all / sizeof all[0]; i++)
            ucol_close(all[i]);
        return;
    }
    static const char *const english[] = {"cote", "coté", "côte", "côté"};
    check(sorted(en, english, 4));
    static const char *const french[] = {"cote", "côte", "coté", "côté"};
    check(sorted(fr_CA, french, 4));
    static const char *const german[] = {"Ärger", "Arzt", "Bar", "Zebra"};
    check(sorted(de, german, 4));
    static const char *const swedish[] = {"Arzt", "Bar", "Zebra", "Ärger"};
    check(sorted(sv, swedish, 4));
    static const char *const book[] = {"Adler", "Äb", "Af"};
    check(sorted(phonebook, book, 3)); /* Ä is "Ae" */
    static const char *const plain_de[] = {"Äb", "Adler", "Af"};
    check(sorted(de, plain_de, 3));
    static const char *const pinyin[] = {"阿", "八", "文", "中"};
    check(sorted(zh, pinyin, 4));
    static const char *const strokes[] = {"一", "八", "中", "阿"};
    check(sorted(stroke, strokes, 4));
    static const char *const kana[] = {"あ", "か", "さ", "漢"};
    check(sorted(ja, kana, 4));
    ucol_setStrength(ja, UCOL_SECONDARY);
    check(ucol_strcoll(ja, U("あ"), -1, U("ア"), -1) == UCOL_EQUAL && ucol_strcoll(ja, U("か"), -1, U("が"), -1) == UCOL_LESS);
    static const char *const thai[] = {"กา", "เก", "ขา"};
    check(sorted(th, thai, 3)); /* the prevowel is reordered */

    /* Strength, and numeric order. */
    ucol_setStrength(en, UCOL_PRIMARY);
    check(ucol_strcoll(en, U("resume"), -1, U("Résumé"), -1) == UCOL_EQUAL);
    ucol_setStrength(en, UCOL_SECONDARY);
    check(ucol_strcoll(en, U("resume"), -1, U("Résumé"), -1) == UCOL_LESS);
    check(ucol_strcoll(en, U("resume"), -1, U("Resume"), -1) == UCOL_EQUAL);
    ucol_setStrength(en, UCOL_TERTIARY);
    check(ucol_strcoll(en, U("resume"), -1, U("Resume"), -1) == UCOL_LESS);
    check(ucol_strcoll(en, U("file10"), -1, U("file2"), -1) == UCOL_LESS);
    ucol_setAttribute(en, UCOL_NUMERIC_COLLATION, UCOL_ON, &error);
    check(U_SUCCESS(error) && ucol_strcoll(en, U("file10"), -1, U("file2"), -1) == UCOL_GREATER);
    ucol_setAttribute(en, UCOL_CASE_FIRST, UCOL_UPPER_FIRST, &error);
    check(U_SUCCESS(error) && ucol_strcoll(en, U("Abc"), -1, U("abc"), -1) == UCOL_LESS);
    /* Intl.Collator's options come as a tag's keywords. */
    char id[ULOC_FULLNAME_CAPACITY];
    uloc_forLanguageTag("en-u-ka-shifted", id, sizeof id, NULL, &error);
    check(U_SUCCESS(error) && strcmp(id, "en@colalternate=shifted") == 0);
    UCollator *alternate = collator(id, 1);
    check(alternate && ucol_getAttribute(alternate, UCOL_ALTERNATE_HANDLING, &error) == UCOL_SHIFTED);
    check(alternate && ucol_strcoll(alternate, U("e-mail"), -1, U("email"), -1) == UCOL_EQUAL);
    check(ucol_strcoll(en, U("e-mail"), -1, U("email"), -1) == UCOL_LESS);
    if (alternate) {
        ucol_setStrength(alternate, UCOL_QUATERNARY);
        check(ucol_strcoll(alternate, U("e-mail"), -1, U("email"), -1) != UCOL_EQUAL);
        ucol_close(alternate);
    }

    /* A sort key's bytes, pinned. */
    uint8_t key[64];
    int32_t n = ucol_getSortKey(root, U("abc"), -1, key, sizeof key);
    static const uint8_t abc[] = {0x2b, 0x2d, 0x2f, 0x01, 0x07, 0x01, 0x07, 0x00};
    check(n == (int32_t)sizeof abc && memcmp(key, abc, sizeof abc) == 0);
    if (n != (int32_t)sizeof abc || memcmp(key, abc, sizeof abc) != 0) {
        printf("icu-test: key:");
        for (int32_t i = 0; i < n && i < 64; i++)
            printf(" 0x%02x", key[i]);
        printf("\n");
    }

    /* Find in page: German, at primary strength. */
    UStringSearch *search = usearch_openFromCollator(U("bar"), -1, U("Ein Bär und eine Bar."), -1, de, NULL, &error);
    check(search != NULL && U_SUCCESS(error));
    if (search) {
        ucol_setStrength(de, UCOL_PRIMARY);
        usearch_reset(search);
        int32_t first = usearch_first(search, &error);
        int32_t second = usearch_next(search, &error);
        int32_t third = usearch_next(search, &error);
        check(U_SUCCESS(error) && first == 4 && second == 17 && third == USEARCH_DONE);
        usearch_close(search);
        ucol_setStrength(de, UCOL_TERTIARY);
    }

    /* Hostile rules. */
    UParseError parse;
    error = U_ZERO_ERROR;
    UCollator *bad = ucol_openRules(U("&a < b <<< [unclosed"), -1, UCOL_DEFAULT, UCOL_DEFAULT, &parse, &error);
    check(bad == NULL && U_FAILURE(error));
    error = U_ZERO_ERROR;
    bad = ucol_openRules(U("& < a"), -1, UCOL_DEFAULT, UCOL_DEFAULT, &parse, &error);
    check(bad == NULL && U_FAILURE(error));
    error = U_ZERO_ERROR;
    bad = ucol_openRules(U("&z < a < b < c"), -1, UCOL_DEFAULT, UCOL_DEFAULT, &parse, &error);
    check(bad != NULL && U_SUCCESS(error));
    if (bad) {
        check(ucol_strcoll(bad, U("z"), -1, U("a"), -1) == UCOL_LESS);
        check(ucol_strcoll(bad, U("c"), -1, U("y"), -1) == UCOL_GREATER);
        ucol_close(bad);
    }
    /* Long rules: a thousand resets, each putting 一 after a again. */
    static UChar rules[4000];
    int32_t r = 0;
    for (int i = 0; i < 1000; i++) {
        rules[r++] = '&';
        rules[r++] = 'a';
        rules[r++] = '<';
        rules[r++] = 0x4E00;
    }
    error = U_ZERO_ERROR;
    bad = ucol_openRules(rules, r, UCOL_DEFAULT, UCOL_DEFAULT, &parse, &error);
    check(bad != NULL && U_SUCCESS(error));
    if (bad) {
        check(ucol_strcoll(bad, U("a"), -1, U("一"), -1) == UCOL_LESS && ucol_strcoll(bad, U("一"), -1, U("b"), -1) == UCOL_LESS);
        ucol_close(bad);
    }
    /* Long strings that differ only at the end. */
    static UChar long_a[20001], long_b[20001];
    for (int i = 0; i < 20000; i++)
        long_a[i] = long_b[i] = (UChar)(i % 2 ? 0x00E9 : 'e');
    long_b[19999] = 'f';
    check(ucol_strcoll(de, long_a, 20000, long_b, 20000) == UCOL_LESS);

    ucol_close(en);
    ucol_close(fr_CA);
    ucol_close(de);
    ucol_close(sv);
    ucol_close(phonebook);
    ucol_close(zh);
    ucol_close(stroke);
    ucol_close(ja);
    ucol_close(th);
    ucol_close(root);
}

/* ---- 5. breaking ---- */

/* The boundaries of TEXT by a break iterator of TYPE for LOCALE, written
 * "0 5 6 11" (code units), compared with EXPECTED. */
static int breaks(UBreakIteratorType type, const char *locale, const char *text, const char *expected) {
    UErrorCode error = U_ZERO_ERROR;
    int32_t length;
    const UChar *u = u16(text, &length);
    UBreakIterator *it = ubrk_open(type, locale, u, length, &error);
    if (U_FAILURE(error)) {
        printf("icu-test: ubrk_open(%s): %s\n", locale, u_errorName(error));
        return 0;
    }
    char got[1024];
    size_t used = 0;
    got[0] = 0;
    for (int32_t b = ubrk_first(it); b != UBRK_DONE && used < sizeof got - 16; b = ubrk_next(it))
        used += (size_t)snprintf(got + used, sizeof got - used, used ? " %d" : "%d", (int)b);
    ubrk_close(it);
    if (strcmp(got, expected) == 0)
        return 1;
    printf("icu-test: breaks of \"%s\" (%s): \"%s\"\n", text, locale, got);
    return 0;
}

static int32_t count_breaks(UBreakIteratorType type, const char *locale, const UChar *text, int32_t length) {
    UErrorCode error = U_ZERO_ERROR;
    UBreakIterator *it = ubrk_open(type, locale, text, length, &error);
    if (U_FAILURE(error))
        return -1;
    int32_t count = 0;
    for (int32_t b = ubrk_next(it); b != UBRK_DONE; b = ubrk_next(it))
        count++;
    ubrk_close(it);
    return count;
}

static void breaking(void) {
    /* e + acute, a flag, a family (ZWJ sequence), Hangul jamo, CR LF. */
    check(breaks(UBRK_CHARACTER, "en", "e\u0301\U0001F1EF\U0001F1F5\U0001F468\u200D\U0001F469\u200D\U0001F467\u1100\u1161\u11A8\r\n",
                 "0 2 6 14 17 19"));
    check(breaks(UBRK_WORD, "en", "Hello, world! It's 3.14 now.", "0 5 6 7 12 13 14 18 19 23 24 27 28"));
    check(breaks(UBRK_LINE, "en", "The quick (\"brown\") fox can't jump 32.3 feet, right?",
                 "0 4 10 20 24 30 35 40 46 52"));
    check(breaks(UBRK_LINE, "en", "co-operate http://example.com/a/b", "0 3 11 18 30 32 33"));
    /* Japanese: before a small kana, strict does not break and loose does
     * (CSS line-break). */
    check(breaks(UBRK_LINE, "ja@lb=strict", "あぁいゃう", "0 2 4 5"));
    check(breaks(UBRK_LINE, "ja@lb=loose", "あぁいゃう", "0 1 2 3 4 5"));
    check(breaks(UBRK_SENTENCE, "en", "Mr. Smith left. He was tired.", "0 4 16 29"));
    check(breaks(UBRK_SENTENCE, "en@ss=standard", "Mr. Smith left. He was tired.", "0 16 29"));
    /* The dictionaries. */
    check(breaks(UBRK_WORD, "th", "ภาษาไทยง่ายนิดเดียว", "0 4 7 11 14 19"));
    check(breaks(UBRK_LINE, "th", "ภาษาไทยง่ายนิดเดียว", "0 4 7 11 14 19"));
    check(breaks(UBRK_WORD, "zh", "我喜欢学习中文", "0 1 3 5 7"));
    check(breaks(UBRK_WORD, "ja", "日本語を勉強しています", "0 3 4 6 7 9 11"));
    check(breaks(UBRK_WORD, "lo", "ສະບາຍດີປະເທດລາວ", "0 7 12 15"));
    check(breaks(UBRK_WORD, "km", "សួស្តីប្រទេសកម្ពុជា", "0 6 12 19"));
    check(breaks(UBRK_WORD, "my", "မင်္ဂလာပါမြန်မာ", "0 7 9 15"));

    /* Long text: 2000 times the Thai sentence, 5 words each. */
    static UChar thai[2000 * 19 + 1];
    int32_t one;
    const UChar *sentence = u16("ภาษาไทยง่ายนิดเดียว", &one);
    for (int i = 0; i < 2000; i++)
        memcpy(thai + i * one, sentence, sizeof(UChar) * (size_t)one);
    check(one == 19 && count_breaks(UBRK_WORD, "th", thai, 2000 * one) == 2000 * 5);

    /* Hostile rules. */
    UParseError parse;
    UErrorCode error = U_ZERO_ERROR;
    UBreakIterator *bad = ubrk_openRules(U("$x = [abc; !!forward; $x+;"), -1, NULL, 0, &parse, &error);
    check(bad == NULL && U_FAILURE(error));
    error = U_ZERO_ERROR;
    bad = ubrk_openRules(U("$undefined+;"), -1, NULL, 0, &parse, &error);
    check(bad == NULL && U_FAILURE(error));
    error = U_ZERO_ERROR;
    bad = ubrk_openRules(U("!!chain; [a-z]+; [0-9]+;"), -1, U("abc123def"), -1, &parse, &error);
    check(bad != NULL && U_SUCCESS(error));
    if (bad) {
        check(ubrk_next(bad) == 3 && ubrk_next(bad) == 6 && ubrk_next(bad) == 9 && ubrk_next(bad) == UBRK_DONE);
        ubrk_close(bad);
    }
}

/* ---- 6. normalization and IDNA ---- */

static void normalization(void) {
    UErrorCode error = U_ZERO_ERROR;
    const UNormalizer2 *nfc = unorm2_getNFCInstance(&error), *nfd = unorm2_getNFDInstance(&error),
                       *nfkc = unorm2_getNFKCInstance(&error), *nfkd = unorm2_getNFKDInstance(&error),
                       *casefold = unorm2_getNFKCCasefoldInstance(&error);
    check(U_SUCCESS(error) && nfc && nfd && nfkc && nfkd && casefold);
    if (!(nfc && nfd && nfkc && nfkd && casefold))
        return;
    UChar out[256];
    int32_t n = unorm2_normalize(nfd, U("é한Å"), -1, out, 256, &error);
    check(U_SUCCESS(error) && same("nfd", out, n, "e\u0301\u1112\u1161\u11ABA\u030A"));
    n = unorm2_normalize(nfc, U("e\u0301\u1112\u1161\u11AB\u212B"), -1, out, 256, &error);
    check(U_SUCCESS(error) && same("nfc", out, n, "é한Å"));
    n = unorm2_normalize(nfkc, U("ﬁ①ｶﾞ½"), -1, out, 256, &error);
    check(U_SUCCESS(error) && same("nfkc", out, n, "fi1ガ1\u20442"));
    n = unorm2_normalize(nfkd, U("ﬁｶﾞ"), -1, out, 256, &error);
    check(U_SUCCESS(error) && same("nfkd", out, n, "fi\u30AB\u3099"));
    n = unorm2_normalize(casefold, U("Straße\u00AD ＡＢＣ"), -1, out, 256, &error);
    check(U_SUCCESS(error) && same("nfkc_cf", out, n, "strasse abc"));
    check(unorm2_isNormalized(nfc, U("é"), -1, &error) && !unorm2_isNormalized(nfc, U("e\u0301"), -1, &error));
    check(unorm2_quickCheck(nfc, U("a\u0301"), -1, &error) == UNORM_MAYBE);
    /* Canonical reordering: a long run of marks in two classes comes out
     * with every 220 before every 230, each class in its order. */
    enum { PAIRS = 2000 };
    static UChar marks[1 + 2 * PAIRS], reordered[1 + 2 * PAIRS + 16];
    marks[0] = 'a';
    for (int i = 0; i < PAIRS; i++) {
        marks[1 + 2 * i] = 0x0301;
        marks[2 + 2 * i] = 0x0316;
    }
    n = unorm2_normalize(nfd, marks, 1 + 2 * PAIRS, reordered, 1 + 2 * PAIRS + 16, &error);
    int ordered = U_SUCCESS(error) && n == 1 + 2 * PAIRS && reordered[0] == 'a';
    for (int i = 0; ordered && i < PAIRS; i++)
        ordered = reordered[1 + i] == 0x0316 && reordered[1 + PAIRS + i] == 0x0301;
    check(ordered);
    /* NFC composes the first acute with the a and keeps the rest in order. */
    n = unorm2_normalize(nfc, marks, 1 + 2 * PAIRS, reordered, 1 + 2 * PAIRS + 16, &error);
    check(U_SUCCESS(error) && n == 2 * PAIRS && reordered[0] == 0x00E1 && reordered[1] == 0x0316 && reordered[n - 1] == 0x0301);

    /* IDNA, as WebKit's URL parser opens it. */
    UIDNA *idna = uidna_openUTS46(UIDNA_CHECK_BIDI | UIDNA_CHECK_CONTEXTJ | UIDNA_NONTRANSITIONAL_TO_UNICODE |
                                      UIDNA_NONTRANSITIONAL_TO_ASCII, &error);
    check(idna != NULL && U_SUCCESS(error));
    if (!idna)
        return;
    struct {
        const char *name, *ascii;
    } const names[] = {
        {"Bücher.example", "xn--bcher-kva.example"},
        {"faß.de", "xn--fa-hia.de"},
        {"日本語.jp", "xn--wgv71a119e.jp"},
        {"ПРИМЕР.рф", "xn--e1afmkfd.xn--p1ai"},
        {"ＥＸＡＭＰＬＥ。com", "example.com"},
        {"مثال.إختبار", "xn--mgbh0fb.xn--kgbechtv"},
    };
    for (size_t i = 0; i < sizeof names / sizeof names[0]; i++) {
        UIDNAInfo info = UIDNA_INFO_INITIALIZER;
        n = uidna_nameToASCII(idna, U(names[i].name), -1, out, 256, &info, &error);
        check(U_SUCCESS(error) && info.errors == 0 && same("toASCII", out, n, names[i].ascii));
    }
    UIDNAInfo info = UIDNA_INFO_INITIALIZER;
    n = uidna_nameToUnicode(idna, U("xn--bcher-kva.xn--wgv71a119e"), -1, out, 256, &info, &error);
    check(U_SUCCESS(error) && info.errors == 0 && same("toUnicode", out, n, "bücher.日本語"));
    /* Each error it must find. */
    struct {
        const char *name;
        uint32_t error;
    } const wrong[] = {
        {"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.com", UIDNA_ERROR_LABEL_TOO_LONG},
        {"a..b", UIDNA_ERROR_EMPTY_LABEL},
        {"a\u200Db.com", UIDNA_ERROR_CONTEXTJ},
        {"xn--a.com", UIDNA_ERROR_INVALID_ACE_LABEL},
        {"-abc.com", UIDNA_ERROR_LEADING_HYPHEN},
        {"\u0301a.com", UIDNA_ERROR_LEADING_COMBINING_MARK},
        {"\u05D0a1.com", UIDNA_ERROR_BIDI},
        {"a\uFFFDb.com", UIDNA_ERROR_DISALLOWED},
    };
    for (size_t i = 0; i < sizeof wrong / sizeof wrong[0]; i++) {
        UIDNAInfo bad = UIDNA_INFO_INITIALIZER;
        uidna_nameToASCII(idna, U(wrong[i].name), -1, out, 256, &bad, &error);
        check(U_SUCCESS(error) && (bad.errors & wrong[i].error));
        if (!(bad.errors & wrong[i].error))
            printf("icu-test: idna %s: errors 0x%x\n", wrong[i].name, (unsigned)bad.errors);
    }
    /* A name longer than DNS allows: 5 labels of 60. */
    static char too_long[5 * 61 + 1];
    for (int i = 0; i < 5 * 61; i++)
        too_long[i] = (char)(i % 61 == 60 ? '.' : 'a');
    too_long[5 * 61 - 1] = 0;
    info = (UIDNAInfo)UIDNA_INFO_INITIALIZER;
    static UChar long_out[400];
    uidna_nameToASCII(idna, U(too_long), -1, long_out, 400, &info, &error);
    check(U_SUCCESS(error) && (info.errors & UIDNA_ERROR_DOMAIN_NAME_TOO_LONG));
    uidna_close(idna);
}

/* ---- 7. formats ---- */

#define NOON_NEW_YEARS_EVE 1798718400000.0 /* 2026-12-31 12:00 UTC */
#define NOON_JULY 1782907200000.0          /* 2026-07-01 12:00 UTC */

static int date_is(const char *locale, const char *zone, const char *pattern_or_skeleton, int skeleton, UDate when,
                   const char *expected) {
    UErrorCode error = U_ZERO_ERROR;
    UChar pattern[128];
    int32_t n;
    if (skeleton) {
        UDateTimePatternGenerator *generator = udatpg_open(locale, &error);
        n = udatpg_getBestPattern(generator, U(pattern_or_skeleton), -1, pattern, 128, &error);
        udatpg_close(generator);
    } else {
        n = u_strlen(U(pattern_or_skeleton));
        u_strcpy(pattern, U(pattern_or_skeleton));
    }
    UDateFormat *format = udat_open(UDAT_PATTERN, UDAT_PATTERN, locale, U(zone), -1, pattern, n, &error);
    UChar out[256];
    n = udat_format(format, when, out, 256, NULL, &error);
    udat_close(format);
    if (U_FAILURE(error)) {
        printf("icu-test: date %s %s: %s\n", locale, pattern_or_skeleton, u_errorName(error));
        return 0;
    }
    return same(locale, out, n, expected);
}

static int date_style_is(const char *locale, UDateFormatStyle date, UDateFormatStyle time, const char *zone, UDate when,
                         const char *expected) {
    UErrorCode error = U_ZERO_ERROR;
    UDateFormat *format = udat_open(time, date, locale, U(zone), -1, NULL, 0, &error);
    UChar out[256];
    int32_t n = udat_format(format, when, out, 256, NULL, &error);
    udat_close(format);
    if (U_FAILURE(error)) {
        printf("icu-test: date style %s: %s\n", locale, u_errorName(error));
        return 0;
    }
    return same(locale, out, n, expected);
}

static int number_is(const char *locale, const char *skeleton, const char *number, const char *expected) {
    UErrorCode error = U_ZERO_ERROR;
    UNumberFormatter *formatter = unumf_openForSkeletonAndLocale(U(skeleton), -1, locale, &error);
    UFormattedNumber *result = unumf_openResult(&error);
    unumf_formatDecimal(formatter, number, -1, result, &error);
    UChar out[256];
    int32_t n = unumf_resultToString(result, out, 256, &error);
    unumf_closeResult(result);
    unumf_close(formatter);
    if (U_FAILURE(error)) {
        printf("icu-test: number %s %s: %s\n", locale, skeleton, u_errorName(error));
        return 0;
    }
    return same(skeleton, out, n, expected);
}

static int plural_is(const char *locale, double number, const char *expected) {
    UErrorCode error = U_ZERO_ERROR;
    UPluralRules *rules = uplrules_open(locale, &error);
    UChar out[32];
    int32_t n = uplrules_select(rules, number, out, 32, &error);
    uplrules_close(rules);
    return U_SUCCESS(error) && same("plural", out, n, expected);
}

static void formats(void) {
    /* Dates: skeletons, as Intl.DateTimeFormat asks. */
    check(date_is("en_US", "UTC", "yMMMMd", 1, NOON_NEW_YEARS_EVE, "December 31, 2026"));
    check(date_is("de_DE", "UTC", "yMMMMd", 1, NOON_NEW_YEARS_EVE, "31. Dezember 2026"));
    check(date_is("ja_JP", "UTC", "yMMMMd", 1, NOON_NEW_YEARS_EVE, "2026年12月31日"));
    check(date_is("en_US", "UTC", "yMMMMEEEEdjmm", 1, NOON_NEW_YEARS_EVE, "Thursday, December 31, 2026 at 12:00\u202FPM"));
    check(date_is("de_DE", "UTC", "yMMMMEEEEdjmm", 1, NOON_NEW_YEARS_EVE, "Donnerstag, 31. Dezember 2026 um 12:00"));
    check(date_is("ja_JP", "UTC", "yMMMMEEEEdjmm", 1, NOON_NEW_YEARS_EVE, "2026年12月31日木曜日 12:00"));
    check(date_style_is("en_US", UDAT_FULL, UDAT_FULL, "UTC", NOON_NEW_YEARS_EVE,
                        "Thursday, December 31, 2026 at 12:00:00\u202FPM Coordinated Universal Time"));
    check(date_style_is("de_DE", UDAT_MEDIUM, UDAT_SHORT, "Europe/Berlin", NOON_NEW_YEARS_EVE, "31.12.2026, 13:00"));
    /* Time zones: New York in summer and winter, Kolkata's half hour. */
    check(date_is("en_US", "America/New_York", "yyyy-MM-dd HH:mm zzzz", 0, NOON_JULY, "2026-07-01 08:00 Eastern Daylight Time"));
    check(date_is("en_US", "America/New_York", "yyyy-MM-dd HH:mm zzzz", 0, NOON_NEW_YEARS_EVE,
                  "2026-12-31 07:00 Eastern Standard Time"));
    check(date_is("en_US", "Asia/Kolkata", "HH:mm ZZZZZ", 0, NOON_NEW_YEARS_EVE, "17:30 +05:30"));
    check(date_is("de_DE", "Europe/Berlin", "HH:mm z", 0, NOON_JULY, "14:00 MESZ"));
    /* Other calendars. */
    check(date_style_is("he@calendar=hebrew", UDAT_LONG, UDAT_NONE, "UTC", NOON_NEW_YEARS_EVE, "כ״א בטבת תשפ״ז"));
    check(date_style_is("ja@calendar=japanese", UDAT_LONG, UDAT_NONE, "UTC", NOON_NEW_YEARS_EVE, "令和8年12月31日"));
    check(date_style_is("th_TH", UDAT_LONG, UDAT_NONE, "UTC", NOON_NEW_YEARS_EVE, "31 ธันวาคม 2569"));
    check(date_style_is("ar_EG", UDAT_SHORT, UDAT_NONE, "UTC", NOON_NEW_YEARS_EVE, "٣١\u200F/١٢\u200F/٢٠٢٦"));

    /* Numbers. */
    check(number_is("en_US", "", "1234567.891", "1,234,567.891"));
    check(number_is("de_DE", "", "1234567.891", "1.234.567,891"));
    check(number_is("fr_FR", "", "1234567.891", "1\u202F234\u202F567,891"));
    check(number_is("hi_IN", "", "1234567.891", "12,34,567.891"));
    check(number_is("ar_EG", "", "1234567.891", "١٬٢٣٤٬٥٦٧٫٨٩١"));
    check(number_is("ja_JP", "", "1234567.891", "1,234,567.891"));
    check(number_is("th-u-nu-thai", "", "123", "๑๒๓"));
    check(number_is("de_DE", "currency/EUR", "1234.567", "1.234,57\u00A0€"));
    check(number_is("en_US", "currency/EUR", "1234.567", "€1,234.57"));
    check(number_is("ja_JP", "currency/JPY", "1234.567", "￥1,235"));
    check(number_is("en_US", "compact-short", "1234567", "1.2M"));
    check(number_is("de_DE", "compact-long", "1234567", "1,2 Millionen"));
    check(number_is("ja_JP", "compact-short", "123456789", "1.2億"));
    check(number_is("en_US", "percent scale/100", "0.256", "25.6%"));
    check(number_is("de_DE", "percent scale/100", "0.256", "25,6\u00A0%"));
    check(number_is("en_US", "measure-unit/length-kilometer unit-width-full-name", "12.5", "12.5 kilometers"));
    check(number_is("de_DE", "measure-unit/length-kilometer unit-width-full-name", "1", "1 Kilometer"));
    check(number_is("en_US", "scientific", "123456", "1.23456E5"));
    check(number_is("en_US", "precision-integer", "-0.4", "-0"));
    /* A number past double's range is formatted whole: 401 digits and
     * 133 separators. */
    UErrorCode error = U_ZERO_ERROR;
    UNumberFormatter *formatter = unumf_openForSkeletonAndLocale(U(""), -1, "en_US", &error);
    UFormattedNumber *result = unumf_openResult(&error);
    unumf_formatDecimal(formatter, "1e400", -1, result, &error);
    check(U_SUCCESS(error) && unumf_resultToString(result, NULL, 0, &error) == 534 && error == U_BUFFER_OVERFLOW_ERROR);
    error = U_ZERO_ERROR;
    unumf_formatDecimal(formatter, "1e9999999999", -1, result, &error);
    check(U_FAILURE(error));
    unumf_closeResult(result);
    unumf_close(formatter);

    error = U_ZERO_ERROR;
    UNumberFormat *spell = unum_open(UNUM_SPELLOUT, NULL, 0, "en", NULL, &error);
    UChar out[256];
    int32_t n = unum_format(spell, 123, out, 256, NULL, &error);
    check(U_SUCCESS(error) && same("spellout en", out, n, "one hundred twenty-three"));
    unum_close(spell);
    spell = unum_open(UNUM_SPELLOUT, NULL, 0, "de", NULL, &error);
    n = unum_format(spell, 21, out, 256, NULL, &error);
    check(U_SUCCESS(error) && same("spellout de", out, n, "ein\u00ADund\u00ADzwanzig"));
    unum_close(spell);
    UNumberFormat *parser = unum_open(UNUM_DECIMAL, NULL, 0, "de_DE", NULL, &error);
    int32_t position = 0;
    double parsed = unum_parseDouble(parser, U("1.234,5"), -1, &position, &error);
    check(U_SUCCESS(error) && parsed == 1234.5 && position == 7);
    error = U_ZERO_ERROR;
    position = 0;
    unum_parseDouble(parser, U("abc"), -1, &position, &error);
    check(U_FAILURE(error));
    unum_close(parser);
    error = U_ZERO_ERROR;

    /* Plural rules. */
    check(plural_is("en", 1, "one") && plural_is("en", 2, "other") && plural_is("en", 0, "other"));
    check(plural_is("ar", 0, "zero") && plural_is("ar", 1, "one") && plural_is("ar", 2, "two") && plural_is("ar", 3, "few") && plural_is("ar", 11, "many") &&
          plural_is("ar", 100, "other"));
    check(plural_is("ru", 21, "one") && plural_is("ru", 22, "few") && plural_is("ru", 25, "many"));
    check(plural_is("ja", 1, "other"));
    check(plural_is("pl", 1.5, "other") && plural_is("cy", 6, "many"));

    /* Lists. */
    static const UChar a[] = {'a', 0}, b[] = {'b', 0}, c[] = {'c', 0};
    const UChar *items[3] = {a, b, c};
    int32_t lengths[3] = {1, 1, 1};
    const char *list_locales[3] = {"en", "de", "ja"}, *list_expected[3] = {"a, b, and c", "a, b und c", "a、b、c"};
    for (int i = 0; i < 3; i++) {
        UListFormatter *list = ulistfmt_openForType(list_locales[i], ULISTFMT_TYPE_AND, ULISTFMT_WIDTH_WIDE, &error);
        n = ulistfmt_format(list, items, lengths, 3, out, 256, &error);
        check(U_SUCCESS(error) && same("list", out, n, list_expected[i]));
        ulistfmt_close(list);
    }
    UListFormatter *list = ulistfmt_openForType("en", ULISTFMT_TYPE_OR, ULISTFMT_WIDTH_WIDE, &error);
    n = ulistfmt_format(list, items, lengths, 3, out, 256, &error);
    check(U_SUCCESS(error) && same("list or", out, n, "a, b, or c"));
    ulistfmt_close(list);

    /* Relative times. */
    struct {
        const char *locale;
        double offset;
        const char *expected;
    } const relative[] = {{"en", 3, "in 3 days"}, {"de", -3, "vor 3 Tagen"}, {"ja", 3, "3 日後"}, {"ar", -2, "قبل يومين"}};
    for (size_t i = 0; i < sizeof relative / sizeof relative[0]; i++) {
        URelativeDateTimeFormatter *format =
            ureldatefmt_open(relative[i].locale, NULL, UDAT_STYLE_LONG, UDISPCTX_CAPITALIZATION_NONE, &error);
        n = ureldatefmt_formatNumeric(format, relative[i].offset, UDAT_REL_UNIT_DAY, out, 256, &error);
        check(U_SUCCESS(error) && same("relative", out, n, relative[i].expected));
        ureldatefmt_close(format);
    }
    URelativeDateTimeFormatter *format = ureldatefmt_open("en", NULL, UDAT_STYLE_LONG, UDISPCTX_CAPITALIZATION_NONE, &error);
    n = ureldatefmt_format(format, 1, UDAT_REL_UNIT_DAY, out, 256, &error);
    check(U_SUCCESS(error) && same("relative", out, n, "tomorrow"));
    ureldatefmt_close(format);

    /* Display names. */
    ULocaleDisplayNames *names = uldn_open("ja", ULDN_STANDARD_NAMES, &error);
    n = uldn_localeDisplayName(names, "de", out, 256, &error);
    check(U_SUCCESS(error) && same("name", out, n, "ドイツ語"));
    uldn_close(names);
    names = uldn_open("en", ULDN_STANDARD_NAMES, &error);
    n = uldn_localeDisplayName(names, "zh_Hant_TW", out, 256, &error);
    check(U_SUCCESS(error) && same("name", out, n, "Chinese (Traditional, Taiwan)"));
    n = uldn_regionDisplayName(names, "DE", out, 256, &error);
    check(U_SUCCESS(error) && same("region", out, n, "Germany"));
    n = uldn_scriptDisplayName(names, "Deva", out, 256, &error);
    check(U_SUCCESS(error) && same("script", out, n, "Devanagari"));
    uldn_close(names);
    names = uldn_open("ar", ULDN_STANDARD_NAMES, &error);
    n = uldn_languageDisplayName(names, "en", out, 256, &error);
    check(U_SUCCESS(error) && same("name ar", out, n, "الإنجليزية"));
    uldn_close(names);
}

/* ---- 8. converters ---- */

struct known {
    const char *name;           /* as WebKit opens it */
    const char *bytes;          /* in that encoding */
    int length;
    const char *text;           /* the same, in UTF-8 */
};

/* WebKit's TextCodecICU names (and EncodingTables' four), each with a
 * text and its bytes, from the encodings' tables. */
static const struct known knowns[] = {
    {"ISO-8859-2", "\xA1\xB1\xA3", 3, "ĄąŁ"},
    {"ISO-8859-4", "\xA1\xA2\xBD", 3, "ĄĸŊ"},
    {"ISO-8859-5", "\xB0\xD0\xEF", 3, "Аая"},
    {"ISO-8859-10", "\xA1\xBD\xFF", 3, "Ą―ĸ"},
    {"ISO-8859-13", "\xA1\xC0\xFF", 3, "”Ą’"},
    {"ISO-8859-14", "\xA1\xA2\xFF", 3, "Ḃḃÿ"},
    {"ISO-8859-15", "\xA4\xBC\xBE", 3, "€ŒŸ"},
    {"KOI8-R", "\xF0\xD2\xC9\xD7\xC5\xD4", 6, "Привет"},
    {"macintosh", "\x80\xA5\xDB", 3, "Ä•€"},
    {"windows-1250", "\x8A\x80\xB9", 3, "Š€ą"},
    {"windows-1251", "\xC0\xFF\x88", 3, "Ая€"},
    {"windows-1254", "\xD0\xDD\xFE", 3, "Ğİş"},
    {"windows-1256", "\x81\xC7\xE4", 3, "پان"},
    {"windows-1258", "\xD2\xDE\xF5", 3, "\u0309\u0303ơ"},
    {"x-mac-cyrillic", "\x80\x9F\xDF", 3, "АЯя"},
    {"x-mac-greek", "\xA1\xC1\xE1", 3, "ΓΝα"},
    {"x-mac-centraleurroman", "\x81\x84\x8C", 3, "ĀĄĆ"},
    {"x-mac-turkish", "\xDA\xDB\xDC", 3, "Ğğİ"},
    {"EUC-TW", "\xC4\xA1\xC4\xA2", 4, "一乙"},
    {"EUC-JP", "\xC6\xFC\xCB\xDC\xB8\xEC\x8E\xB1", 8, "日本語ｱ"},
    {"Big-5", "\xA4\xA4\xA4\xE5", 4, "中文"},
    {"windows-949", "\xC7\xD1\xB1\xB9\x8C\x63", 6, "한국똠"},
    {"gb18030", "\xD6\xD0\xCE\xC4\x81\x30\x84\x36\x90\x30\x81\x30", 12, "中文¥\U00010000"},
    /* The algorithmic ones, code rather than data. */
    {"UTF-8", "\xE2\x82\xAC\xF0\x9F\x98\x80", 7, "€😀"},
    {"UTF-16LE", "\xAC\x20\x3D\xD8\x00\xDE", 6, "€😀"},
    {"UTF-16BE", "\x20\xAC\xD8\x3D\xDE\x00", 6, "€😀"},
    {"ISO-8859-1", "\xE9\xFF", 2, "éÿ"},
    {"US-ASCII", "abc", 3, "abc"},
};

static int convert_is(const struct known *k) {
    UErrorCode error = U_ZERO_ERROR;
    UConverter *converter = ucnv_open(k->name, &error);
    if (U_FAILURE(error)) {
        printf("icu-test: ucnv_open(%s): %s\n", k->name, u_errorName(error));
        return 0;
    }
    UChar text[64];
    int32_t n = ucnv_toUChars(converter, text, 64, k->bytes, k->length, &error);
    int ok = U_SUCCESS(error) && same(k->name, text, n, k->text);
    char bytes[64];
    int32_t want;
    const UChar *u = u16(k->text, &want);
    int32_t m = ucnv_fromUChars(converter, bytes, 64, u, want, &error);
    if (!U_SUCCESS(error) || m != k->length || memcmp(bytes, k->bytes, (size_t)m) != 0) {
        printf("icu-test: %s from Unicode: %s, %d bytes\n", k->name, u_errorName(error), (int)m);
        ok = 0;
    }
    ucnv_close(converter);
    return ok;
}

static int well_formed(const UChar *text, int32_t length) {
    for (int32_t i = 0; i < length; i++) {
        if (U16_IS_LEAD(text[i]) && i + 1 < length && U16_IS_TRAIL(text[i + 1]))
            i++;
        else if (U16_IS_SURROGATE(text[i]))
            return 0;
    }
    return 1;
}

static void converters(void) {
    for (size_t i = 0; i < sizeof knowns / sizeof knowns[0]; i++)
        check(convert_is(&knowns[i]));
    /* Not in the data: ISO-8859-16 (not in ICU's default data either:
     * WebKit leaves it out, as on Linux), and what the filter left out -
     * among them the tables ISO-2022-JP needs: WebKit's own decoders take
     * Shift_JIS, ISO-2022-JP, EUC-KR and the single-byte encodings. */
    static const char *const absent[] = {"ISO-8859-16", "ibm-37", "Shift_JIS", "windows-1252", "ISO-8859-7", "EUC-KR",
                                         "ISO-2022-JP", "ISO-2022-KR"};
    for (size_t i = 0; i < sizeof absent / sizeof absent[0]; i++) {
        UErrorCode error = U_ZERO_ERROR;
        UConverter *converter = ucnv_open(absent[i], &error);
        check(converter == NULL && U_FAILURE(error));
        if (converter) {
            printf("icu-test: %s opened\n", absent[i]);
            ucnv_close(converter);
        }
    }
    /* The names WebKit asks for are known (cnvalias). */
    UErrorCode error = U_ZERO_ERROR;
    const char *canonical = ucnv_getCanonicalName("x-mac-cyrillic", "IANA", &error);
    check(U_SUCCESS(error) && canonical == NULL);
    canonical = ucnv_getCanonicalName("ISO-8859-2", "IANA", &error);
    check(U_SUCCESS(error) && canonical && strcmp(canonical, "ibm-912_P100-1995") == 0);

    /* Malformed UTF-8: each maximal part replaced by U+FFFD (as WHATWG's
     * decoder does), or the conversion stopped there. */
    UConverter *utf8 = ucnv_open("UTF-8", &error);
    check(utf8 != NULL);
    if (utf8) {
        UChar out[64];
        static const char bad[] = "a\xF0\x9F\x98" "b\xC0\xAF" "c\xED\xA0\x80" "d\xFF" "e\xE2\x82";
        int32_t n = ucnv_toUChars(utf8, out, 64, bad, (int32_t)sizeof bad - 1, &error);
        check(U_SUCCESS(error) && same("utf-8", out, n, "a\uFFFDb\uFFFD\uFFFDc\uFFFD\uFFFD\uFFFDd\uFFFDe\uFFFD"));
        ucnv_setToUCallBack(utf8, UCNV_TO_U_CALLBACK_STOP, NULL, NULL, NULL, &error);
        check(U_SUCCESS(error));
        n = ucnv_toUChars(utf8, out, 64, bad, (int32_t)sizeof bad - 1, &error);
        check(error == U_TRUNCATED_CHAR_FOUND || error == U_ILLEGAL_CHAR_FOUND);
        error = U_ZERO_ERROR;
        ucnv_close(utf8);
    }
    /* Unpaired surrogates to UTF-8 are replaced by U+FFFD, not written. */
    utf8 = ucnv_open("UTF-8", &error);
    if (utf8) {
        static const UChar lone[] = {'a', 0xD800, 'b', 0xDC00};
        char out[32];
        int32_t n = ucnv_fromUChars(utf8, out, 32, lone, 4, &error);
        check(U_SUCCESS(error) && n == 8 && memcmp(out, "a\xEF\xBF\xBD" "b\xEF\xBF\xBD", 8) == 0);
        if (n != 8)
            printf("icu-test: lone surrogates gave %d bytes\n", (int)n);
        ucnv_close(utf8);
    }
    error = U_ZERO_ERROR;

    /* Random bytes through every converter: no error, well-formed
     * UTF-16, and the same outputs on every machine. */
    uint64_t hash = 0xcbf29ce484222325ull;
    int all_well_formed = 1, all_converted = 1;
    for (size_t i = 0; i < sizeof knowns / sizeof knowns[0]; i++) {
        UConverter *converter = ucnv_open(knowns[i].name, &error);
        if (!converter) {
            all_converted = 0;
            error = U_ZERO_ERROR;
            continue;
        }
        for (int round = 0; round < 200; round++) {
            char bytes[96];
            int32_t length = (int32_t)(rng() % sizeof bytes);
            for (int32_t j = 0; j < length; j++)
                bytes[j] = (char)rng();
            UChar out[256];
            ucnv_reset(converter);
            int32_t n = ucnv_toUChars(converter, out, 256, bytes, length, &error);
            if (U_FAILURE(error)) {
                all_converted = 0;
                error = U_ZERO_ERROR;
                continue;
            }
            all_well_formed &= well_formed(out, n);
            hash = fnv(hash, out, sizeof(UChar) * (size_t)n);
            /* And back: whatever came in goes out, substituted where the
             * encoding lacks a character. */
            char back[1024];
            ucnv_reset(converter);
            ucnv_fromUChars(converter, back, sizeof back, out, n, &error);
            if (U_FAILURE(error)) {
                all_converted = 0;
                error = U_ZERO_ERROR;
            }
        }
        ucnv_close(converter);
    }
    check(all_converted && all_well_formed);
    check(hash == 0x884281d4164d0496ull);
    if (hash != 0x884281d4164d0496ull)
        printf("icu-test: converters' hash 0x%016llx\n", (unsigned long long)hash);

    /* Charset detection. */
    UCharsetDetector *detector = ucsdet_open(&error);
    check(detector != NULL && U_SUCCESS(error));
    if (detector) {
        static const char utf8_text[] = "Grüße aus Köln, schöne Äpfel und Bäume über der Straße, große Öfen.";
        ucsdet_setText(detector, utf8_text, (int32_t)sizeof utf8_text - 1, &error);
        const UCharsetMatch *match = ucsdet_detect(detector, &error);
        check(match && U_SUCCESS(error) && strcmp(ucsdet_getName(match, &error), "UTF-8") == 0);
        /* 日本語の文章です。これは日本語のテキストです。 in EUC-JP */
        static const char euc_jp[] = "\xC6\xFC\xCB\xDC\xB8\xEC\xA4\xCE\xCA\xB8\xBE\xCF\xA4\xC7\xA4\xB9\xA1\xA3"
                                     "\xA4\xB3\xA4\xEC\xA4\xCF\xC6\xFC\xCB\xDC\xB8\xEC\xA4\xCE\xA5\xC6\xA5\xAD"
                                     "\xA5\xB9\xA5\xC8\xA4\xC7\xA4\xB9\xA1\xA3";
        ucsdet_setText(detector, euc_jp, (int32_t)sizeof euc_jp - 1, &error);
        match = ucsdet_detect(detector, &error);
        check(match && U_SUCCESS(error) && strcmp(ucsdet_getName(match, &error), "EUC-JP") == 0);
        ucsdet_close(detector);
    }
}

/* WebKit's EncodingTables.cpp, at run time: one character of BYTES, as
 * its ucnv_toUnicode_span gives it (room for one UTF-16 unit, flushed). */
static UChar first_unit(UConverter *converter, const unsigned char *bytes, int32_t length) {
    UChar out = 0, *target = &out;
    const char *source = (const char *)bytes;
    UErrorCode error = U_ZERO_ERROR;
    ucnv_reset(converter);
    ucnv_toUnicode(converter, &target, &out + 1, &source, source + length, NULL, 1, &error);
    return out;
}

/* The tables WebKit's own CJK decoders (TextCodecCJK: Shift_JIS, EUC-JP,
 * ISO-2022-JP, Big5, EUC-KR, GBK) are built from, by EncodingTables.cpp's
 * loops, with the counts it stops the process on
 * (RELEASE_ASSERT_WITH_SECURITY_IMPLICATION) and a hash of each table. */
static void webkit_tables(void) {
    UErrorCode error = U_ZERO_ERROR;
    UConverter *euc_jp = ucnv_open("EUC-JP", &error), *big5 = ucnv_open("Big-5", &error),
               *euc_kr = ucnv_open("windows-949", &error), *gb = ucnv_open("gb18030", &error);
    check(U_SUCCESS(error) && euc_jp && big5 && euc_kr && gb);
    if (!(euc_jp && big5 && euc_kr && gb)) {
        ucnv_close(euc_jp);
        ucnv_close(big5);
        ucnv_close(euc_kr);
        ucnv_close(gb);
        return;
    }
    uint64_t hash[5] = {0xcbf29ce484222325ull, 0xcbf29ce484222325ull, 0xcbf29ce484222325ull, 0xcbf29ce484222325ull,
                        0xcbf29ce484222325ull};
    int jis0208 = 0, jis0212 = 0, big5_count = 0, euc_kr_count = 0, gb_replaced = 0;
    for (int i = 0; i < 94; i++) {
        for (int j = 0; j < 94; j++) {
            unsigned char two[2] = {(unsigned char)(0xA1 + i), (unsigned char)(0xA1 + j)};
            UChar c = first_unit(euc_jp, two, 2);
            uint16_t pointer = (uint16_t)(i * 94 + j);
            if (c != 0xFFFD) {
                jis0208++;
                hash[0] = fnv(fnv(hash[0], &pointer, 2), &c, 2);
            }
            unsigned char three[3] = {0x8F, (unsigned char)(0xA1 + i), (unsigned char)(0xA1 + j)};
            c = first_unit(euc_jp, three, 3);
            if (c != 0xFFFD && pointer < 7708) {
                jis0212++;
                hash[1] = fnv(fnv(hash[1], &pointer, 2), &c, 2);
            }
        }
    }
    /* Big5: every pointer from the first of WebKit's big5PointerRanges to
     * the end of its last, a pin of ICU's table (WebKit's own count,
     * 18590, is the length of its ranges and needs nothing of the data;
     * the pointers in them that ICU gives U+FFFD for are among WebKit's
     * big5Extras, which it fills in itself). */
    for (uint16_t pointer = 942; pointer < 19782; pointer++) {
        unsigned char two[2] = {(unsigned char)(pointer / 157 + 0x81), (unsigned char)(pointer % 157)};
        two[1] = (unsigned char)(two[1] + (two[1] < 0x3F ? 0x40 : 0x62));
        UChar c = first_unit(big5, two, 2);
        if (c != 0xFFFD) {
            big5_count++;
            hash[2] = fnv(fnv(hash[2], &pointer, 2), &c, 2);
        }
    }
    for (uint16_t pointer = 0; pointer < 23750; pointer++) {
        if (pointer >= 13776 && pointer < 13870)
            continue;
        unsigned char two[2] = {(unsigned char)(pointer / 190 + 0x81), (unsigned char)(pointer % 190 + 0x41)};
        UChar c = first_unit(euc_kr, two, 2);
        if (c != 0xFFFD) {
            euc_kr_count++;
            hash[3] = fnv(fnv(hash[3], &pointer, 2), &c, 2);
        }
    }
    for (uint16_t pointer = 0; pointer < 23940; pointer++) {
        unsigned char two[2] = {(unsigned char)(pointer / 190 + 0x81), (unsigned char)(pointer % 190)};
        two[1] = (unsigned char)(two[1] + (two[1] < 0x3F ? 0x40 : 0x41));
        UChar c = first_unit(gb, two, 2);
        if (c == 0xFFFD)
            gb_replaced++;
        hash[4] = fnv(hash[4], &c, 2);
    }
    /* JIS X 0208 with WebKit's 388 extras makes its 7724. */
    check(jis0208 + 388 == 7724);
    check(jis0212 == 6067);
    check(euc_kr_count == 17048);
    check(gb_replaced == 0);
    check(big5_count == 18778);
    static const uint64_t hashes[5] = {0x8c81c1444827dda2ull, 0xae870543b96dffa4ull, 0x8ccd620b73ef541dull, 0x32f35c867ddaf35dull,
                                       0x562628529fbc4432ull};
    for (int i = 0; i < 5; i++) {
        check(hash[i] == hashes[i]);
        if (hash[i] != hashes[i])
            printf("icu-test: table %d: %d %d %d %d %d, hash 0x%016llx\n", i, jis0208, jis0212, big5_count, euc_kr_count,
                   gb_replaced, (unsigned long long)hash[i]);
    }
    ucnv_close(euc_jp);
    ucnv_close(big5);
    ucnv_close(euc_kr);
    ucnv_close(gb);
}

/* ---- 9. threads ---- */

struct work {
    int ok;
};

static void *worker(void *argument) {
    struct work *work = argument;
    work->ok = 1;
    for (int round = 0; round < 50; round++) {
        UErrorCode error = U_ZERO_ERROR;
        UCollator *sv = ucol_open("sv", &error);
        if (!sv || ucol_strcoll(sv, U("Ärger"), -1, U("Zebra"), -1) != UCOL_GREATER)
            work->ok = 0;
        ucol_close(sv);
        if (!number_is("de_DE", "currency/EUR", "1234.567", "1.234,57\u00A0€"))
            work->ok = 0;
        int32_t length;
        const UChar *thai = u16("ภาษาไทยง่ายนิดเดียว", &length);
        if (count_breaks(UBRK_WORD, "th", thai, length) != 5)
            work->ok = 0;
    }
    return NULL;
}

static void threads(void) {
    pthread_t thread[4];
    struct work work[4];
    int started[4], count = 0;
    for (int i = 0; i < 4; i++) {
        started[i] = pthread_create(&thread[i], NULL, worker, &work[i]) == 0;
        count += started[i];
    }
    check(count == 4);
    int ok = 1;
    for (int i = 0; i < 4; i++) {
        if (!started[i])
            continue;
        pthread_join(thread[i], NULL);
        ok &= work[i].ok;
    }
    check(ok);
}

int main(void) {
    port_start();
    UErrorCode error = U_ZERO_ERROR;
    u_setMemoryFunctions(NULL, count_alloc, count_realloc, count_free, &error);
    check(U_SUCCESS(error));
    built_in();
    data_file();
    if (!data_map)
        return port_done();
    locales();
    collation();
    breaking();
    normalization();
    formats();
    converters();
    webkit_tables();
    threads();
    /* Everything closed: once ICU lets go of its caches, nothing is left. */
    printf("icu-test: peak %ld blocks; %ld blocks, %ld bytes before u_cleanup\n", blocks_peak, blocks_live, bytes_live);
    in_cleanup = 1;
    u_cleanup();
    in_cleanup = 0;
    check(blocks_live == 0 && bytes_live == 0);
    check(cleanup_live <= 5);
    if (cleanup_live)
        printf("icu-test: u_cleanup made %ld blocks it did not free\n", cleanup_live);
    if (blocks_live)
        printf("icu-test: %ld blocks (%ld bytes) left\n", blocks_live, bytes_live);
    check(munmap((void *)data_map, data_size) == 0);
    return port_done();
}
