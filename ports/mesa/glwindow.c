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

/* Kept on the GPU (K229, k229-compose-1): when Mesa draws with virgl -
 * on the host's GPU - the picture need not come back at all. After the
 * first frame at a size, the context's colour texture is shared with
 * the display (OSMesaTaajShareFront) and handed to the window
 * (taaj_window_buffer); once the display answers that it composes the
 * window from it (TAAJ_WINDOW_BUFFERED, TAAJ_WINDOW_ON_GPU), glFinish
 * stops copying the picture back (OSMesaTaajKeepOnGpu) - the frame is
 * drawn, composed and shown on the host, and only the commands cross.
 * Until that answer, and whenever the display says the GPU's pixels
 * are gone or refused, the picture is copied into the window's memory
 * as before, so the window always shows the last frame. A resize
 * shares the new texture after the first frame at the new size, and
 * copies back meanwhile. TAAJ_GLWINDOW_READBACK=1 in the environment
 * never shares: the copy back always, to measure one against the other
 * (glspin's numbers). */
enum gpu_state {
    GPU_NO,       /* not virgl, refused, or not wanted: copied back */
    GPU_TO_SHARE, /* share at the next present */
    GPU_ASKED,    /* handed to the display, no answer yet: copied back */
    GPU_ON,       /* the display composes from the texture: nothing copied */
};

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
    /* Kept on the GPU (k229-compose-1). */
    enum gpu_state gpu;
};

/* The copy back on (GPU_ON: off). */
static void gpu_set(taaj_glwindow *gw, enum gpu_state state)
{
    gw->gpu = state;
    OSMesaTaajKeepOnGpu(gw->context, state == GPU_ON);
}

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
    /* Mesa draws with virgl when the machine's GPU has 3D and this
     * program was given "gpu3d": then its frames may stay there. */
    const char *renderer = (const char *)glGetString(GL_RENDERER);
    const char *readback = getenv("TAAJ_GLWINDOW_READBACK");
    int wanted = readback == NULL || strcmp(readback, "1") != 0;
    gw->gpu = wanted && renderer != NULL && strncmp(renderer, "virgl", 5) == 0 ? GPU_TO_SHARE : GPU_NO;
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
    /* OSMesa's copy into the pixels happens here (flush_front) - none
     * once the display composes the window from the GPU's texture. */
    glFinish();
    if (!gw->direct && gw->gpu != GPU_ON)
        convert(gw);
    /* The first frame at this size drawn: its texture exists now, and is
     * shared. Refused: copied back, as before (and not asked again). */
    if (gw->gpu == GPU_TO_SHARE) {
        GLuint share;
        unsigned long long proof;
        if (OSMesaTaajShareFront(gw->context, &share, &proof) && taaj_window_buffer(gw->window, share, proof) == 0)
            gw->gpu = GPU_ASKED;
        else
            gw->gpu = GPU_NO;
    }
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
        if (taaj_window_resize(gw->window, event->u.resize.width, event->u.resize.height) != 0)
            break;
        /* A new texture at the new size, made at its first frame: copied
         * back until it is shared and taken (k229-compose-1). */
        if (gw->gpu != GPU_NO)
            gpu_set(gw, GPU_TO_SHARE);
        if (bind(gw) != 0) {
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
    case TAAJ_WINDOW_BUFFERED:
        /* The display's answer (k229-compose-1): composed from the
         * texture - nothing copied back from now on; refused - copied
         * back for good; gone (the texture destroyed, the GPU's driver
         * started again) - copied back, and shared again at the next
         * present. An answer about an earlier texture, after a resize,
         * changes nothing: that one is asked about anew. */
        if (gw->gpu == GPU_ASKED || gw->gpu == GPU_ON) {
            if (event->u.on == TAAJ_WINDOW_ON_GPU)
                gpu_set(gw, GPU_ON);
            else if (event->u.on == TAAJ_WINDOW_GPU_GONE)
                gpu_set(gw, GPU_TO_SHARE);
            else
                gpu_set(gw, GPU_NO);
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

int taaj_glwindow_on_gpu(const taaj_glwindow *gw)
{
    return gw != NULL && gw->gpu == GPU_ON;
}

taaj_window *taaj_glwindow_window(taaj_glwindow *gw)
{
    return gw != NULL ? gw->window : NULL;
}

OSMesaContext taaj_glwindow_context(taaj_glwindow *gw)
{
    return gw != NULL ? gw->context : NULL;
}
