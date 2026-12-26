/* glwindow.h - OpenGL in a TheTaaJ window (ports/mesa, K230, mesa-3):
 * Mesa's OSMesa context drawing into a window opened by libc's
 * taaj/window.h, presented to the display.
 *
 * What it does for a program:
 *   - opens the window and an OSMesa context (softpipe), made current;
 *   - draws straight into the window's own pixels when the screen's
 *     format is one OSMesa writes (8 bits a channel, blue lowest - the
 *     usual XRGB8888 - or red lowest), and otherwise into a buffer of
 *     its own, converted at each present;
 *   - presents a frame: glFinish, then the whole window damaged;
 *   - answers the display's RESIZE (new pixels, the context made
 *     current on them, glViewport set) and REDRAW (the last frame
 *     damaged again) itself, and passes both on;
 *   - paces frames to the display's: each present asks the display to
 *     say when the frame is on the screen (window-frames-1), and
 *     taaj_glwindow_until_frame says how long to wait for events -
 *     until that answer - before drawing the next. The display composes
 *     at most once a tick (display-frame-1, 100 a second); a frame
 *     drawn before the last was shown would be drawn over unseen.
 *
 * A typical loop (ports/mesa/glspin.c):
 *
 *     taaj_glwindow *gw = taaj_glwindow_open("spin", 640, 480, 16);
 *     for (;;) {
 *         struct taaj_window_event e;
 *         int r;
 *         while ((r = taaj_glwindow_event(gw, &e, taaj_glwindow_until_frame(gw))) == 1)
 *             if (e.kind == TAAJ_WINDOW_CLOSE) goto done;
 *         if (r < 0) break;            // the display has gone
 *         draw();                      // GL calls
 *         taaj_glwindow_present(gw);
 *     }
 *   done:
 *     taaj_glwindow_close(gw);
 *
 * One thread, as taaj/window.h: the context is current in the thread
 * that opened it. Errors are NULL or -1 with errno, as taaj/window.h's
 * (taaj_window_open's for the window; ENOMEM, EIO when Mesa refused). */
#ifndef TAAJ_GLWINDOW_H
#define TAAJ_GLWINDOW_H

#include <GL/osmesa.h>
#include <stdint.h>
#include <taaj/window.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct taaj_glwindow taaj_glwindow;

/* Opens a window `width` x `height` titled `title`, and an RGBA OSMesa
 * context with a depth buffer of `depth_bits` (0, 16, 24 or 32), made
 * current on the window's pixels, rows from the top. */
taaj_glwindow *taaj_glwindow_open(const char *title, uint32_t width, uint32_t height, int depth_bits);

/* The context closed, then the window. NULL does nothing. */
void taaj_glwindow_close(taaj_glwindow *gw);

/* The size drawn at now (it changes at a RESIZE). */
void taaj_glwindow_size(const taaj_glwindow *gw, uint32_t *width, uint32_t *height);

/* 1 when OSMesa draws straight into the window's pixels, 0 when into a
 * buffer of the library's, converted at each present. */
int taaj_glwindow_direct(const taaj_glwindow *gw);

/* The last frame presented, as OSMesa wrote it: `width` x `height`
 * pixels of 4 bytes, `*stride` pixels from one row's start to the next,
 * in `*layout`: OSMESA_BGRA (bytes B, G, R, A) or OSMESA_RGBA - the
 * window's own pixels when direct. For a program checking what it drew
 * (glspin's hash). Any out pointer may be NULL. */
const uint32_t *taaj_glwindow_frame(const taaj_glwindow *gw, size_t *stride, GLenum *layout);

/* Ends the frame: glFinish (OSMesa copies its picture into the pixels),
 * converted if not direct, and the whole window presented
 * (taaj_window_present: damaged, and the display asked when it is
 * shown) - never waiting on the display (a gone display shows at the
 * next event). 0, or -1 (EIO: a resize left the context nothing to draw
 * in). */
int taaj_glwindow_present(taaj_glwindow *gw);

/* Milliseconds to wait for events before the next frame - until the
 * display says the last one is shown (a TAAJ_WINDOW_SHOWN event, passed
 * on by taaj_glwindow_event) - or 0 when it is due now
 * (taaj_window_until_frame: a display that does not answer paces it by
 * its tick). */
int taaj_glwindow_until_frame(const taaj_glwindow *gw);

/* The next event, waiting up to `timeout_ms` (negative: no limit, 0:
 * only looks). 1 with *event set, 0 at the time limit, -1 when the
 * display has gone (EPIPE). A RESIZE is answered before it is passed
 * on: the pixels are the new size, the context current on them and
 * glViewport the whole window - draw the next frame (a projection that
 * depends on the shape, set again); -1 if the context could not be put
 * on the new pixels (ENOMEM, EIO), and nothing more can be drawn. A
 * REDRAW damages the last frame again. As taaj_window_event, it may
 * wait past the time limit if what came was a message libc skips. */
int taaj_glwindow_event(taaj_glwindow *gw, struct taaj_window_event *event, int timeout_ms);

/* 1 when the display composes the window from the context's texture on
 * the host's GPU and nothing is copied back (k229-compose-1: Mesa draws
 * with virgl, and the display took the texture); 0 when each frame is
 * copied into the window's pixels. A TAAJ_WINDOW_BUFFERED event, passed
 * on by taaj_glwindow_event, says each change. TAAJ_GLWINDOW_READBACK=1
 * in the environment: always copied. */
int taaj_glwindow_on_gpu(const taaj_glwindow *gw);

/* The window and the context, for what this library does not wrap. */
taaj_window *taaj_glwindow_window(taaj_glwindow *gw);
OSMesaContext taaj_glwindow_context(taaj_glwindow *gw);

#ifdef __cplusplus
}
#endif

#endif
