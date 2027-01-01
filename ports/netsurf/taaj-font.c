/*
 * NetSurf's text on TheTaaJ (k235-fonts-1): the framebuffer front end's
 * font back end, over libc's taaj/font.h - TheTaaJ's own TrueType
 * rasteriser (the ttf crate), not the front end's built-in bitmap font
 * or FreeType. tools/build-netsurf.sh copies this file to
 * netsurf/frontends/framebuffer/font_taaj.c, and Makefile.config's
 * NETSURF_FB_FONTLIB := taaj builds it in that font_internal.c's place;
 * netsurf-taaj.patch has framebuffer.c draw text with fb_font_plot and
 * the toolkit's text widgets size their font as for FreeType.
 *
 * The fonts: DejaVu Sans Mono and DejaVu Sans built in, then /fonts'
 * (TAAJ_FONT_DIR: tools/put-fonts.sh puts them on a disk) - DejaVu Sans
 * Mono's bold and oblique faces, and Noto's for Chinese, Japanese,
 * Korean, the Indian scripts and Thai - each read the first time it is
 * wanted. The families (k235-fonts-2): CSS's monospace is DejaVu Sans
 * Mono; serif is DejaVu Serif (/fonts/serif: regular and bold, italic
 * made from them); sans-serif, cursive, fantasy and the default are
 * DejaVu Sans (/fonts/serif's place taken by it if there is no serif,
 * and both by the monospace if /fonts/sans is not there either). Bold
 * is a weight of 700 or more, italic CSS's italic or oblique; a style
 * without a face is made from the nearest one. Sizes are CSS's points at the browser's
 * DPI, as font_freetype.c has them.
 *
 * Measuring (the layout table's width, position and split) and drawing
 * (fb_font_plot) use the same glyphs, so a line is broken where it is
 * drawn to end. The glyphs' coverage is blended onto the page with
 * libnsfb's nsfb_plot_glyph8: anti-aliased text. What the fonts say
 * (a font loaded, or one left out) goes to the program's output as
 * "[netsurf] ..." lines, as the fetcher's do.
 */

#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>

#include <libnsfb.h>
#include <libnsfb_plot.h>
#include <taaj/font.h>

#include "utils/nsoption.h"
#include "netsurf/browser.h"
#include "netsurf/layout.h"
#include "netsurf/plot_style.h"

#include "framebuffer/gui.h"
#include "framebuffer/font.h"

#define BOLD_WEIGHT 700

static taaj_fonts *fonts;
/* What CSS's serif is drawn in: DejaVu Serif, or DejaVu Sans without it. */
static unsigned serif_family = TAAJ_FONT_SANS;

/* What the fonts have to say, said. */
static void
fb_font_notes(void)
{
	const char *note;
	bool said = false;

	while ((note = taaj_fonts_note(fonts)) != NULL) {
		printf("[netsurf] %s\n", note);
		said = true;
	}
	if (said)
		fflush(stdout);
}

static unsigned
fb_font_style(const plot_font_style_t *fstyle)
{
	unsigned style = 0;

	if (fstyle->weight >= BOLD_WEIGHT)
		style |= TAAJ_FONT_BOLD;
	if ((fstyle->flags & FONTF_ITALIC) || (fstyle->flags & FONTF_OBLIQUE))
		style |= TAAJ_FONT_ITALIC;
	switch (fstyle->family) {
	case PLOT_FONT_FAMILY_MONOSPACE:
		break;
	case PLOT_FONT_FAMILY_SERIF:
		style |= serif_family;
		break;
	default:
		style |= TAAJ_FONT_SANS;
		break;
	}
	return style;
}

/* Pixels per em: the style's points (in PLOT_STYLE_SCALE's units) at
 * the browser's DPI, rounded. taaj/font.h holds it at its largest. */
static int
fb_font_pixels(const plot_font_style_t *fstyle)
{
	long long scale = 72LL * PLOT_STYLE_SCALE;
	long long pixels = ((long long)fstyle->size * browser_get_dpi() + scale / 2) / scale;

	if (pixels < 1)
		return 1;
	if (pixels > TAAJ_FONT_SIZE_MAX)
		return TAAJ_FONT_SIZE_MAX;
	return (int)pixels;
}

/* exported interface documented in framebuffer/font.h */
bool
fb_font_init(void)
{
	size_t offered, sans, serif;

	fonts = taaj_fonts_new((size_t)nsoption_int(fb_font_cachesize) * 1024);
	if (fonts == NULL)
		return false;
	offered = taaj_fonts_load(fonts, TAAJ_FONT_DIR);
	sans = taaj_fonts_load_family(fonts, TAAJ_FONT_SANS, TAAJ_FONT_SANS_DIR);
	serif = taaj_fonts_load_family(fonts, TAAJ_FONT_SERIF, TAAJ_FONT_SERIF_DIR);
	serif_family = serif > 0 ? TAAJ_FONT_SERIF : TAAJ_FONT_SANS;
	printf("[netsurf] fonts: TrueType, DejaVu Sans Mono built in, %zu more from %s, %zu sans-serif faces from %s, %zu serif from %s\n",
	       offered, TAAJ_FONT_DIR, sans, TAAJ_FONT_SANS_DIR, serif, TAAJ_FONT_SERIF_DIR);
	fflush(stdout);
	return true;
}

/* exported interface documented in framebuffer/font.h */
bool
fb_font_finalise(void)
{
	taaj_fonts_free(fonts);
	fonts = NULL;
	return true;
}

/* exported interface documented in framebuffer/font.h */
nserror
fb_font_width(const plot_font_style_t *fstyle,
	      const char *string, size_t length,
	      int *width)
{
	*width = taaj_font_width(fonts, fb_font_style(fstyle), fb_font_pixels(fstyle), string, length);
	fb_font_notes();
	return NSERROR_OK;
}

/* exported interface documented in framebuffer/font.h */
nserror
fb_font_position(const plot_font_style_t *fstyle,
		 const char *string, size_t length,
		 int x, size_t *char_offset, int *actual_x)
{
	*char_offset = taaj_font_position(fonts, fb_font_style(fstyle), fb_font_pixels(fstyle), string, length, x, actual_x);
	fb_font_notes();
	return NSERROR_OK;
}

/**
 * Find where to split a string to make it fit a width: at the last
 * space before it passes x, as font_freetype.c and font_internal.c do
 * (char_offset == length: no split possible).
 */
static nserror
fb_font_split(const plot_font_style_t *fstyle,
	      const char *string, size_t length,
	      int x, size_t *char_offset, int *actual_x)
{
	*char_offset = taaj_font_split(fonts, fb_font_style(fstyle), fb_font_pixels(fstyle), string, length, x, actual_x);
	fb_font_notes();
	return NSERROR_OK;
}

/* exported interface documented in framebuffer/font.h */
nserror
fb_font_plot(nsfb_t *nsfb, const plot_font_style_t *fstyle,
	     int x, int y, const char *text, size_t length)
{
	unsigned style = fb_font_style(fstyle);
	int size = fb_font_pixels(fstyle);
	size_t at = 0;
	taaj_glyph glyph;
	nsfb_bbox_t loc;

	while (at < length) {
		at = taaj_font_next(fonts, style, size, text, length, at, &glyph);
		if (glyph.coverage != NULL) {
			loc.x0 = x + glyph.left;
			loc.y0 = y - glyph.top;
			loc.x1 = loc.x0 + (int)glyph.width;
			loc.y1 = loc.y0 + (int)glyph.height;
			nsfb_plot_glyph8(nsfb, &loc, glyph.coverage, (int)glyph.width, fstyle->foreground);
		}
		x += glyph.advance;
	}
	fb_font_notes();
	return NSERROR_OK;
}

static struct gui_layout_table layout_table = {
	.width = fb_font_width,
	.position = fb_font_position,
	.split = fb_font_split,
};

struct gui_layout_table *framebuffer_layout_table = &layout_table;

/* UTF-8 is the local encoding: no conversion table, as FreeType's. */
struct gui_utf8_table *framebuffer_utf8_table = NULL;
