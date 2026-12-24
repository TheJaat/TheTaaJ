/*
 * NetSurf's image/png and image/jpeg content handler for TheTaaJ (K235's
 * step 3, k235-web-1): the pictures decoded by libc's taaj/image.h (the
 * image crate's PNG and JPEG decoders), not libpng or libjpeg.
 * tools/build-netsurf.sh copies this file to
 * netsurf/content/handlers/image/taaj_image.c; netsurf-taaj.patch builds
 * it and registers its types in image.c.
 *
 * A picture is decoded once, when all of it has come (data_complete),
 * into the NetSurf bitmap it is drawn from. Its size is bounded before
 * anything is taken for it: TAAJ_IMAGE_SIDE_MAX (8192) pixels a side and
 * TAAJ_IMAGE_PIXELS_MAX (16 megapixels, 64 MiB of RGBA) in all. A file
 * that is broken, not what its type says, or larger than that is an
 * error for the content (content_broadcast_error): the page shows the
 * picture as broken - its alt text, or nothing - and carries on. Each
 * one refused is said on standard output, for the boot test:
 *   [netsurf] picture URL refused: REASON
 */

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <taaj/image.h>

#include "utils/utils.h"
#include "utils/messages.h"
#include "utils/nsurl.h"
#include "netsurf/plotters.h"
#include "netsurf/bitmap.h"
#include "netsurf/content.h"
#include "content/llcache.h"
#include "content/content_protected.h"
#include "content/content_factory.h"
#include "desktop/gui_internal.h"
#include "desktop/bitmap.h"

typedef struct taaj_image_content {
	struct content base;
	struct bitmap *bitmap;	/* the decoded picture, once converted */
} taaj_image_content;

static nserror taaj_image_create(const content_handler *handler,
		lwc_string *imime_type, const struct http_parameter *params,
		llcache_handle *llcache, const char *fallback_charset,
		bool quirks, struct content **c)
{
	taaj_image_content *image;
	nserror error;

	image = calloc(1, sizeof(*image));
	if (image == NULL)
		return NSERROR_NOMEM;
	error = content__init(&image->base, handler, imime_type, params,
			llcache, fallback_charset, quirks);
	if (error != NSERROR_OK) {
		free(image);
		return error;
	}
	*c = (struct content *)image;
	return NSERROR_OK;
}

/* The picture's pixels, copied into a new NetSurf bitmap: NULL if there
 * is no memory for one. */
static struct bitmap *taaj_image_bitmap(const taaj_image *decoded)
{
	uint32_t width = taaj_image_width(decoded);
	uint32_t height = taaj_image_height(decoded);
	const uint8_t *pixels = taaj_image_pixels(decoded);
	bool opaque = taaj_image_opaque(decoded) == 1;
	struct bitmap *bitmap;
	unsigned char *buffer;
	size_t rowstride;
	uint32_t y;

	bitmap = guit->bitmap->create(width, height, opaque ? BITMAP_OPAQUE : BITMAP_NONE);
	if (bitmap == NULL)
		return NULL;
	buffer = guit->bitmap->get_buffer(bitmap);
	rowstride = guit->bitmap->get_rowstride(bitmap);
	if (buffer == NULL || rowstride < (size_t)width * 4) {
		guit->bitmap->destroy(bitmap);
		return NULL;
	}
	for (y = 0; y < height; y++)
		memcpy(buffer + y * rowstride, pixels + (size_t)y * width * 4, (size_t)width * 4);
	bitmap_format_to_client(bitmap, &(bitmap_fmt_t) {
		.layout = BITMAP_LAYOUT_R8G8B8A8,
		.pma = false,
	});
	guit->bitmap->set_opaque(bitmap, opaque);
	guit->bitmap->modified(bitmap);
	return bitmap;
}

static bool taaj_image_convert(struct content *c)
{
	taaj_image_content *image = (taaj_image_content *)c;
	const uint8_t *data;
	const char *reason = NULL, *url;
	size_t size;
	taaj_image *decoded;
	int kind;
	char *title;

	data = content__get_source_data(c, &size);
	url = nsurl_access(llcache_handle_get_url(c->llcache));
	kind = taaj_image_kind(data, size);
	decoded = taaj_image_decode(data, size, TAAJ_IMAGE_SIDE_MAX, TAAJ_IMAGE_PIXELS_MAX, &reason);
	if (decoded == NULL) {
		printf("[netsurf] picture %s refused: %s\n", url, reason != NULL ? reason : "not decoded");
		fflush(stdout);
		content_broadcast_error(c, kind == TAAJ_IMAGE_PNG ? NSERROR_PNG_ERROR : NSERROR_INVALID, reason);
		return false;
	}
	image->bitmap = taaj_image_bitmap(decoded);
	c->width = taaj_image_width(decoded);
	c->height = taaj_image_height(decoded);
	taaj_image_free(decoded);
	if (image->bitmap == NULL) {
		content_broadcast_error(c, NSERROR_NOMEM, NULL);
		return false;
	}
	c->size += (size_t)c->width * c->height * 4;

	title = messages_get_buff(kind == TAAJ_IMAGE_PNG ? "PNGTitle" : "JPEGTitle",
			nsurl_access_leaf(llcache_handle_get_url(c->llcache)),
			c->width, c->height);
	if (title != NULL) {
		content__set_title(c, title);
		free(title);
	}
	content_set_ready(c);
	content_set_done(c);
	content_set_status(c, "");
	return true;
}

static bool taaj_image_redraw(struct content *c, struct content_redraw_data *data,
		const struct rect *clip, const struct redraw_context *ctx)
{
	taaj_image_content *image = (taaj_image_content *)c;
	bitmap_flags_t flags = BITMAPF_NONE;

	(void)clip;
	if (image->bitmap == NULL)
		return false;
	if (data->repeat_x)
		flags |= BITMAPF_REPEAT_X;
	if (data->repeat_y)
		flags |= BITMAPF_REPEAT_Y;
	return ctx->plot->bitmap(ctx, image->bitmap, data->x, data->y,
			data->width, data->height, data->background_colour,
			flags) == NSERROR_OK;
}

static void taaj_image_destroy(struct content *c)
{
	taaj_image_content *image = (taaj_image_content *)c;

	if (image->bitmap != NULL)
		guit->bitmap->destroy(image->bitmap);
	image->bitmap = NULL;
}

static nserror taaj_image_clone(const struct content *old, struct content **newc)
{
	taaj_image_content *image;
	nserror error;

	image = calloc(1, sizeof(*image));
	if (image == NULL)
		return NSERROR_NOMEM;
	error = content__clone(old, &image->base);
	if (error != NSERROR_OK) {
		content_destroy(&image->base);
		return error;
	}
	/* Cloned by decoding the same bytes again. */
	if ((old->status == CONTENT_STATUS_READY || old->status == CONTENT_STATUS_DONE) &&
	    taaj_image_convert(&image->base) == false) {
		content_destroy(&image->base);
		return NSERROR_CLONE_FAILED;
	}
	*newc = (struct content *)image;
	return NSERROR_OK;
}

static void *taaj_image_get_internal(const struct content *c, void *context)
{
	(void)context;
	return ((const taaj_image_content *)c)->bitmap;
}

static content_type taaj_image_content_type(void)
{
	return CONTENT_IMAGE;
}

static bool taaj_image_is_opaque(struct content *c)
{
	taaj_image_content *image = (taaj_image_content *)c;

	return image->bitmap != NULL && guit->bitmap->get_opaque(image->bitmap);
}

static const content_handler taaj_image_content_handler = {
	.create = taaj_image_create,
	.data_complete = taaj_image_convert,
	.destroy = taaj_image_destroy,
	.redraw = taaj_image_redraw,
	.clone = taaj_image_clone,
	.get_internal = taaj_image_get_internal,
	.type = taaj_image_content_type,
	.is_opaque = taaj_image_is_opaque,
	.no_share = false,
};

static const char *taaj_image_types[] = {
	"image/png",
	"image/x-png",
	"image/jpeg",
	"image/jpg",
	"image/pjpeg",
};

/* What the macro below defines, called by image.c's image_init
 * (netsurf-taaj.patch). */
nserror nstaajimage_init(void);

CONTENT_FACTORY_REGISTER_TYPES(nstaajimage, taaj_image_types, taaj_image_content_handler);
