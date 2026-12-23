/* taaj/font.h - TrueType text for C programs (k235-fonts-1): the ttf
 * crate's rasteriser, in libc - the one the desktop, the terminal and
 * the toolkit draw with. NetSurf's font back end is the first to use it.
 *
 * The fonts: DejaVu Sans Mono and DejaVu Sans, built in (Latin, Greek,
 * Cyrillic, Hebrew, Arabic and the rest fonts/README.txt lists); then
 * those taaj_fonts_load offers from a directory (TAAJ_FONT_DIR, /fonts:
 * DejaVu Sans Mono's bold and oblique faces, Noto's Chinese, Japanese,
 * Korean, Indian scripts and Thai), each read the first time it is
 * wanted; and the proportional families taaj_fonts_load_family offers
 * (/fonts/sans: DejaVu Sans; /fonts/serif: DejaVu Serif). A style without a face of its own is made from the nearest
 * one: bold drawn again a pixel or more to the right, italic slanted.
 * A character no font has is drawn as a box; a control or a zero-width
 * character takes no room. A broken UTF-8 byte is U+FFFD.
 *
 * Measuring and drawing go through the same glyphs (kept in a cache of
 * at most a given number of bytes): a string is exactly as wide as the
 * pen moves drawing it, glyph by glyph with taaj_font_next. Sizes are
 * pixels per em; 0 or less draws nothing, above TAAJ_FONT_SIZE_MAX is
 * drawn (and measured) at TAAJ_FONT_SIZE_MAX.
 *
 * A NULL fonts to a call does nothing and measures 0. One thread at a
 * time per fonts. */
#ifndef _TAAJ_FONT_H
#define _TAAJ_FONT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TAAJ_FONT_BOLD 1u
#define TAAJ_FONT_ITALIC 2u
/* Families (k235-fonts-2), or'ed into the style: 0 is the built-in
 * monospace faces and the fonts to fall back on; a face of another
 * family is drawn only for it, before family 0's, which draw what it has
 * not. */
#define TAAJ_FONT_FAMILY(n) ((unsigned)(n) << 8)
#define TAAJ_FONT_SANS TAAJ_FONT_FAMILY(1)
#define TAAJ_FONT_SERIF TAAJ_FONT_FAMILY(2)
#define TAAJ_FONT_SANS_DIR "/fonts/sans"     /* DejaVu Sans, four faces */
#define TAAJ_FONT_SERIF_DIR "/fonts/serif"   /* DejaVu Serif and Serif Bold */
#define TAAJ_FONT_SIZE_MAX 256                 /* pixels per em */
#define TAAJ_FONT_CACHE_MIN (64u << 10)        /* bytes */
#define TAAJ_FONT_CACHE_MAX (64u << 20)
#define TAAJ_FONT_CACHE_DEFAULT (2u << 20)
#define TAAJ_FONT_FILE_MAX (32u << 20)         /* the largest font file read */
#define TAAJ_FONT_FONTS_MAX 64                 /* built in, added and offered */
#define TAAJ_FONT_DIR "/fonts"

typedef struct taaj_fonts taaj_fonts;

/* A glyph, as taaj_font_next gives it: `width` x `height` coverage
 * bytes, row by row from the top, 0 (none) to 255 (all) - an alpha to
 * blend the text's colour with. Its top-left pixel is `left` pixels
 * right of the pen and `top` pixels above the baseline; the pen then
 * moves `advance` pixels right. `coverage` is NULL when there is nothing
 * to draw (a space), and valid until the next call on the fonts. */
typedef struct taaj_glyph {
    int32_t left, top;
    uint32_t width, height;
    int32_t advance;
    const uint8_t *coverage;
} taaj_glyph;

/* The built-in fonts, glyphs kept in at most `cache_bytes` (0 for
 * TAAJ_FONT_CACHE_DEFAULT; held between TAAJ_FONT_CACHE_MIN and _MAX).
 * taaj_fonts_free gives them back. */
taaj_fonts *taaj_fonts_new(size_t cache_bytes);
/* Every *.ttf file in `directory` offered, in name order: a face of the
 * style its name says ("-Bold", "-Oblique" or "-Italic", both), or one
 * to fall back on. Only its character map is read now. How many were
 * offered. */
size_t taaj_fonts_load(taaj_fonts *fonts, const char *directory);
/* The same, each file a face of `family` (TAAJ_FONT_SANS, ...) as well
 * as of its name's style: the family's faces are read the first time
 * text in it is drawn, the regular one too. */
size_t taaj_fonts_load_family(taaj_fonts *fonts, unsigned family, const char *directory);
/* 1 if the fonts have a face of `family`, loaded or offered. */
int taaj_fonts_has_family(const taaj_fonts *fonts, unsigned family);
/* A font file, whole (copied), a face of `style` (0 for one to fall back
 * on), tried after those there are. 0, or -1 if it is not a TrueType
 * font this reads, is larger than TAAJ_FONT_FILE_MAX, or
 * TAAJ_FONT_FONTS_MAX are held. */
int taaj_fonts_add(taaj_fonts *fonts, unsigned style, const void *data, size_t length);
/* The next thing to tell, in words - "font NAME loaded", or why one was
 * left out - or NULL. Valid until the next call on the fonts. */
const char *taaj_fonts_note(taaj_fonts *fonts);
/* The bytes the glyphs kept take now. */
size_t taaj_fonts_cached(const taaj_fonts *fonts);
void taaj_fonts_free(taaj_fonts *fonts);

/* `style` is TAAJ_FONT_BOLD and TAAJ_FONT_ITALIC or'ed, and a family;
 * `size` pixels per em; `text` `length` bytes of UTF-8. */

/* How wide the text is, in pixels. */
int taaj_font_width(taaj_fonts *fonts, unsigned style, int size, const char *text, size_t length);
/* The character boundary nearest `x` (the earlier of two as near): its
 * byte offset, and its x in *actual_x. */
size_t taaj_font_position(taaj_fonts *fonts, unsigned style, int size, const char *text, size_t length, int x, int *actual_x);
/* Where to break the text to fit `x` pixels: the offset of the last
 * space (not the first byte) before the text passes `x`, and in
 * *actual_x the width before it; if there is none, `length` and the
 * whole width. */
size_t taaj_font_split(taaj_fonts *fonts, unsigned style, int size, const char *text, size_t length, int x, int *actual_x);
/* The glyph of the character at byte `at` into *glyph, and the offset of
 * the next character; `length` (and an empty glyph) at the end. To draw
 * a string: from at = 0 until `length`, each glyph at the pen, then the
 * pen moved by its advance. */
size_t taaj_font_next(taaj_fonts *fonts, unsigned style, int size, const char *text, size_t length, size_t at, taaj_glyph *glyph);

#ifdef __cplusplus
}
#endif

#endif
