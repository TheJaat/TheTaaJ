/* taaj/image.h - PNG and JPEG for C programs (k235-web-1): the image
 * crate's decoders, in libc. NetSurf's image/png and image/jpeg content
 * handlers are the first to use them.
 *
 * The bytes are not trusted. Every size is checked before memory is
 * taken for it: at most TAAJ_IMAGE_SIDE_MAX pixels a side and
 * TAAJ_IMAGE_PIXELS_MAX pixels in all, whatever is asked (a limit of 0,
 * or one above these, is these). A file that is not what it says is
 * NULL with the reason, never a crash: the image crate's decoders are
 * fuzzed (fuzz/), and every read in them is checked.
 *
 * PNG: every colour type and bit depth, interlaced or not, transparency.
 * JPEG: baseline and progressive, one or three components. The pixels
 * are 8-bit RGBA, row by row from the top, not premultiplied. */
#ifndef _TAAJ_IMAGE_H
#define _TAAJ_IMAGE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TAAJ_IMAGE_SIDE_MAX 8192u               /* pixels a side */
#define TAAJ_IMAGE_PIXELS_MAX (16ull << 20)     /* pixels in all: 64 MiB of RGBA */

#define TAAJ_IMAGE_NONE 0
#define TAAJ_IMAGE_PNG 1
#define TAAJ_IMAGE_JPEG 2

typedef struct taaj_image taaj_image;

/* Which kind the bytes are, by their first few: TAAJ_IMAGE_PNG,
 * TAAJ_IMAGE_JPEG, or TAAJ_IMAGE_NONE. */
int taaj_image_kind(const void *bytes, size_t length);
/* The picture in `bytes`, decoded, at most `side_max` pixels a side and
 * `pixels_max` in all (each 0 for the most); taaj_image_free gives it
 * back. NULL if it is broken, not a PNG or JPEG, or too big - and then
 * *reason, if `reason` is not NULL, is why, in words (static). */
taaj_image *taaj_image_decode(const void *bytes, size_t length, uint32_t side_max, uint64_t pixels_max, const char **reason);
uint32_t taaj_image_width(const taaj_image *image);
uint32_t taaj_image_height(const taaj_image *image);
/* width * height * 4 bytes: red, green, blue, alpha. Valid until
 * taaj_image_free. */
const uint8_t *taaj_image_pixels(const taaj_image *image);
/* 1 if every pixel's alpha is 255. */
int taaj_image_opaque(const taaj_image *image);
void taaj_image_free(taaj_image *image);

#ifdef __cplusplus
}
#endif

#endif
