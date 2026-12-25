/* glwindow.c - OpenGL in a TheTaaJ window (ports/mesa, K230, mesa-3):
 * glwindow.h says what it is for.
 *
 * Why OSMesa's own copy is the only one: Mesa's gallium OSMesa never
 * draws into the program's buffer - softpipe draws into a texture of
 * its own, and glFinish (flush_front, frontends/osmesa/osmesa.c) copies
 * the finished picture into the buffer, row by row, all at once. Given
 * the window's pixels as that buffer, the copy lands where the display
 * reads: no second copy, and the window never holds a half-drawn frame
 * (only the instant of the copy, as any program writing its pixels).
 * That needs the screen's format to be one OSMesa writes: 8 bits a
 * channel with blue in the lowest byte (BGRA in memory - XRGB8888, what
 * QEMU's screens are) or red there (RGBA). Any other - 16-bit screens,
 * 10-bit channels - gets a buffer of the library's, converted at each
 * present. */

#include "glwindow.h"

#include <GL/gl.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>

struct taaj_glwindow {
    taaj_window *window;
    OSMesaContext context;
    struct taaj_window_format format;
    /* OSMESA_BGRA or OSMESA_RGBA: what OSMesa writes. */
    GLenum layout;
    /* 1: OSMesa writes the window's pixels; 0: `own`, converted. */
    int direct;
    uint32_t width, height;
    size_t stride;   /* the window's, in pixels */
    uint32_t *own;   /* width * height, when not direct */
    /* A resize left no pixels the context could draw in (taaj_glwindow_event). */
    int broken;
};

/* The layout OSMesa can write straight into pixels of `f`, or 0. */
static GLenum layout_for(const struct taaj_window_format *f)
{
    if (f->red_size != 8 || f->green_size != 8 || f->blue_size != 8 || f->green_shift != 8)
        return 0;
    if (f->red_shift == 16 && f->blue_shift == 0)
        return OSMESA_BGRA; /* bytes B, G, R, A: 0xAARRGGBB */
    if (f->red_shift == 0 && f->blue_shift == 16)
        return OSMESA_RGBA; /* bytes R, G, B, A: 0xAABBGGRR */
    return 0;
}

/* The context made current on the window's pixels as they are now (at
 * open, and after each resize), or on a buffer of the right size. */
static int bind(taaj_glwindow *gw)
{
    uint32_t width, height;
    size_t stride;
    uint32_t *pixels = taaj_window_pixels(gw->window, &width, &height, &stride);
    if (pixels == NULL)
        return -1;
    void *target = pixels;
    size_t row = stride;
    if (!gw->direct) {
        uint32_t *own = realloc(gw->own, (size_t)width * height * 4);
        if (own == NULL) {
            errno = ENOMEM;
            return -1;
        }
        gw->own = own;
        target = own;
        row = width;
    }
    if (!OSMesaMakeCurrent(gw->context, target, GL_UNSIGNED_BYTE, (GLsizei)width, (GLsizei)height)) {
        errno = EIO;
        return -1;
    }
    gw->width = width;
    gw->height = height;
    gw->stride = stride;
    /* Rows from the top, as the window's are (OSMesa's are GL's, from
     * the bottom, unless told), and the window's stride. */
    OSMesaPixelStore(OSMESA_Y_UP, 0);
    OSMesaPixelStore(OSMESA_ROW_LENGTH, (GLint)row);
    glViewport(0, 0, (GLsizei)width, (GLsizei)height);
    return 0;
}

taaj_glwindow *taaj_glwindow_open(const char *title, uint32_t width, uint32_t height, int depth_bits)
{
    if (depth_bits != 0 && depth_bits != 16 && depth_bits != 24 && depth_bits != 32) {
        errno = EINVAL;
        return NULL;
    }
    taaj_glwindow *gw = calloc(1, sizeof *gw);
    if (gw == NULL) {
        errno = ENOMEM;
        return NULL;
    }
    gw->window = taaj_window_open(title, width, height);
    if (gw->window == NULL) {
        free(gw);
        return NULL;
    }
    taaj_window_format(gw->window, &gw->format);
    gw->layout = layout_for(&gw->format);
    gw->direct = gw->layout != 0;
    if (!gw->direct)
        gw->layout = OSMESA_BGRA;
    gw->context = OSMesaCreateContextExt(gw->layout, depth_bits, 0, 0, NULL);
    if (gw->context == NULL) {
        taaj_window_close(gw->window);
        free(gw);
        errno = ENOMEM;
        return NULL;
    }
    if (bind(gw) != 0) {
        int error = errno;
        taaj_glwindow_close(gw);
        errno = error;
        return NULL;
    }
    return gw;
}

void taaj_glwindow_close(taaj_glwindow *gw)
{
    if (gw == NULL)
        return;
    if (gw->context != NULL) {
        if (OSMesaGetCurrentContext() == gw->context)
            OSMesaMakeCurrent(NULL, NULL, 0, 0, 0);
        OSMesaDestroyContext(gw->context);
    }
    taaj_window_close(gw->window);
    free(gw->own);
    free(gw);
}

void taaj_glwindow_size(const taaj_glwindow *gw, uint32_t *width, uint32_t *height)
{
    if (width != NULL)
        *width = gw != NULL ? gw->width : 0;
    if (height != NULL)
        *height = gw != NULL ? gw->height : 0;
}

int taaj_glwindow_direct(const taaj_glwindow *gw)
{
    return gw != NULL && gw->direct;
}

const uint32_t *taaj_glwindow_frame(const taaj_glwindow *gw, size_t *stride, GLenum *layout)
{
    if (gw == NULL) {
        errno = EINVAL;
        return NULL;
    }
    if (layout != NULL)
        *layout = gw->layout;
    if (gw->direct) {
        if (stride != NULL)
            *stride = gw->stride;
        return taaj_window_pixels(gw->window, NULL, NULL, NULL);
    }
    if (stride != NULL)
        *stride = gw->width;
    return gw->own;
}

/* The library's buffer (BGRA) into the window's format. */
static void convert(taaj_glwindow *gw)
{
    const struct taaj_window_format *f = &gw->format;
    uint32_t *pixels = taaj_window_pixels(gw->window, NULL, NULL, NULL);
    if (pixels == NULL)
        return;
    for (uint32_t y = 0; y < gw->height; y++) {
        const uint32_t *from = gw->own + (size_t)y * gw->width;
        uint32_t *to = pixels + (size_t)y * gw->stride;
        for (uint32_t x = 0; x < gw->width; x++) {
            uint32_t p = from[x];
            uint32_t r = (p >> 16) & 0xff, g = (p >> 8) & 0xff, b = p & 0xff;
            to[x] = (r >> (8 - f->red_size)) << f->red_shift | (g >> (8 - f->green_size)) << f->green_shift |
                    (b >> (8 - f->blue_size)) << f->blue_shift;
        }
    }
}

int taaj_glwindow_present(taaj_glwindow *gw)
{
    if (gw == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (gw->broken) {
        errno = EIO;
        return -1;
    }
    /* OSMesa's copy into the pixels happens here (flush_front). */
    glFinish();
    if (!gw->direct)
        convert(gw);
    /* The whole window damaged, and the display asked to say when it is
     * on the screen (window-frames-1): taaj_glwindow_until_frame waits
     * for that answer. mesa-3 paced by a frame clock of one tick
     * instead, guessing the display's pace; libc keeps that clock for a
     * display that does not answer. */
    taaj_window_present(gw->window, 0, 0, gw->width, gw->height);
    return 0;
}

int taaj_glwindow_until_frame(const taaj_glwindow *gw)
{
    if (gw == NULL)
        return 0;
    return taaj_window_until_frame(gw->window);
}

int taaj_glwindow_event(taaj_glwindow *gw, struct taaj_window_event *event, int timeout_ms)
{
    if (gw == NULL || event == NULL) {
        errno = EINVAL;
        return -1;
    }
    int waiting = taaj_window_wait(gw->window, timeout_ms);
    if (waiting <= 0)
        return waiting;
    if (taaj_window_event(gw->window, event) != 0)
        return -1;
    switch (event->kind) {
    case TAAJ_WINDOW_RESIZE:
        /* New pixels, once per RESIZE (the display takes them only when
         * it asked). If libc refuses, the old pixels stay and so does
         * the context's binding: the program draws at the old size. */
        if (taaj_window_resize(gw->window, event->u.resize.width, event->u.resize.height) == 0 && bind(gw) != 0) {
            /* The old pixels are gone and the context could not be put
             * on the new ones (no memory, or Mesa refused the size): no
             * context stays current on memory that is no longer the
             * window's, and the program is told it cannot go on. */
            int error = errno;
            OSMesaMakeCurrent(NULL, NULL, 0, 0, 0);
            gw->broken = 1;
            errno = error;
            return -1;
        }
        break;
    case TAAJ_WINDOW_REDRAW:
        /* The pixels still hold the last frame (OSMesa's copy, or the
         * conversion): shown again. */
        if (!gw->broken)
            taaj_window_damage(gw->window, 0, 0, gw->width, gw->height);
        break;
    default:
        break;
    }
    return 1;
}

taaj_window *taaj_glwindow_window(taaj_glwindow *gw)
{
    return gw != NULL ? gw->window : NULL;
}

OSMesaContext taaj_glwindow_context(taaj_glwindow *gw)
{
    return gw != NULL ? gw->context : NULL;
}
