/*
 * ft-reference.c - the reference images ttf's text quality test compares
 * with (text-1): a line of text drawn by FreeType, light hinting, at 9 to
 * 14 pixels per em, as a PGM of coverage. The font is TheTaaJ's DejaVu
 * Sans Mono (fonts/DejaVuSansMono.ttf: the one the desktop draws Latin
 * with; the DejaVu Sans it carries has only what the other has not).
 *
 *   cc -O2 -o ft-reference ft-reference.c $(pkg-config --cflags --libs freetype2)
 *   ./ft-reference ../../../fonts/DejaVuSansMono.ttf .
 *
 * Writes OUTDIR/ft-SIZE.pgm for each size. Only to make them again: the
 * images are kept in the tree (ttf/tests/text/), so the test needs no
 * FreeType. Made with FreeType 2.14 (Ubuntu 26.04's libfreetype6,
 * "26.5.20" to pkg-config) on 2026-12-10.
 *
 * The line is laid out as the test lays out TheTaaJ's: each glyph's
 * advance rounded to a whole pixel, its bitmap at its left and top from
 * the pen and the baseline, coverages where glyphs meet added (at most
 * 255). The image is 20 ems wide and 2 tall, the baseline 1.5 ems down.
 */
#include <ft2build.h>
#include FT_FREETYPE_H
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "line.h"

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "usage: ft-reference FONT.ttf OUTDIR\n");
        return 2;
    }
    FT_Library library;
    FT_Face face;
    if (FT_Init_FreeType(&library) || FT_New_Face(library, argv[1], 0, &face)) {
        fprintf(stderr, "ft-reference: cannot read %s\n", argv[1]);
        return 1;
    }
    for (int size = 9; size <= 14; size++) {
        FT_Set_Pixel_Sizes(face, 0, size);
        int width = 20 * size, height = 2 * size, baseline = 3 * size / 2;
        unsigned char *image = calloc(width * height, 1);
        int pen = 2;
        for (const char *c = LINE; *c; c++) {
            /* A character the font has not is left out, as the test does. */
            if (!FT_Get_Char_Index(face, (unsigned char)*c) || FT_Load_Char(face, (unsigned char)*c, FT_LOAD_RENDER | FT_LOAD_TARGET_LIGHT)) {
                continue;
            }
            FT_GlyphSlot g = face->glyph;
            for (unsigned row = 0; row < g->bitmap.rows; row++) {
                for (unsigned col = 0; col < g->bitmap.width; col++) {
                    int x = pen + g->bitmap_left + col, y = baseline - g->bitmap_top + row;
                    if (x < 0 || y < 0 || x >= width || y >= height) {
                        continue;
                    }
                    int sum = image[y * width + x] + g->bitmap.buffer[row * g->bitmap.pitch + col];
                    image[y * width + x] = sum > 255 ? 255 : sum;
                }
            }
            pen += (g->advance.x + 32) >> 6;
        }
        char name[1024];
        snprintf(name, sizeof name, "%s/ft-%d.pgm", argv[2], size);
        FILE *out = fopen(name, "wb");
        if (!out) {
            fprintf(stderr, "ft-reference: cannot write %s\n", name);
            return 1;
        }
        fprintf(out, "P5\n%d %d\n255\n", width, height);
        fwrite(image, 1, width * height, out);
        fclose(out);
        free(image);
    }
    return 0;
}
