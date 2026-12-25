/* glspin.c - a turning, lit cube drawn by Mesa in a TheTaaJ window
 * (ports/mesa, K230, mesa-3): the first OpenGL program on the screen.
 *
 *   glspin [--still] [--frames N] [--size WxH] [--tick]
 *   glspin --headless [--frames N] [FILE.ppm]
 *
 * In a window (glwindow.c: OSMesa drawing into the window's pixels) of
 * 640x480 unless --size says, until its close box, Alt+F4, q or Esc. It
 * is Mesa's whole path each frame: the compatibility profile's vertex
 * arrays and fixed-function lighting (Mesa makes the shaders, GLSL's
 * compiler and NIR), the depth test, softpipe's rasteriser.
 *
 *   --still     the first frame only, until g is pressed (then it
 *               turns): what boot tests take a picture of
 *   --frames N  after N frames say how long a frame took, how many were
 *               presented and shown a second, and the time from present
 *               to screen (then go on turning); t then paces by the tick
 *               and times N more, to compare (window-frames-1)
 *   --tick      paced by the tick (10 ms), as before window-frames-1,
 *               not by the display's answers (which are still counted)
 *   --headless  no window: the first frame into memory, its hash said
 *               and, with FILE, written as a PPM; with --frames, N more
 *               drawn and timed. On Linux (make mesa-host) this gives
 *               the hash TheTaaJ's first frame must have.
 *
 * The first frame is made to be the same on every machine to the bit:
 * its cube's turn is a fixed matrix written out below, not sinf and
 * cosf (TheTaaJ's libm and glibc's may differ in a last bit, and so a
 * pixel), and the light has no specular part (powf). Later frames turn
 * by sinf and cosf and are not compared. It is the host's on the PC; on
 * AArch64 one pixel differs by one (mesa-3's Bugs, 3: likely clang's
 * fused multiply-adds in Mesa there), and mesa-test.sh expects that.
 *
 * Says "[glspin] ..." lines - on TheTaaJ in the system log, which the
 * boot test reads (say_at, below): the first frame's hash (FNV-1a of
 * its BGRA rows) and how it reached the window, the times, resizes,
 * "closed". */

/* clock_gettime under -std=c11 on the host (glibc hides it otherwise). */
#define _POSIX_C_SOURCE 200809L

#include <GL/gl.h>
#include <GL/osmesa.h>
#include <errno.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef __TAAJ__
#include <syslog.h>

#include "glwindow.h"
#endif

#define WIDTH 640
#define HEIGHT 480

#define NAME "glspin"

/* What it says: on TheTaaJ, lines of the system log (syslog's
 * "[glspin] ..."), which `log` shows and the boot test reads on every
 * machine - a program's standard output reaches the log only where the
 * screen is not the log (taaj::LOG_IS_SCREEN: on the PC, not on
 * AArch64), so the AArch64 boot, with a screen for glspin's window
 * (mesa-3), saw none of it. Elsewhere (the host), standard output. A
 * failure is an error line ("[glspin] error: FAIL: ..."). */
static void say_at(int failure, const char *format, ...) __attribute__((__format__(__printf__, 2, 3)));
static void say_at(int failure, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
#ifdef __TAAJ__
    vsyslog(failure ? LOG_ERR : LOG_INFO, format, arguments);
#else
    (void)failure;
    printf("[%s] ", NAME);
    vprintf(format, arguments);
    putchar('\n');
#endif
    va_end(arguments);
}
#define say(...) say_at(0, __VA_ARGS__)

/* The clear colour: 24/255, 44/255, 72/255 are those bytes exactly, and
 * no other part of the desktop is this colour - the boot test finds the
 * window on the screen by it (glspin-check.py). */
#define CLEAR_R 24
#define CLEAR_G 44
#define CLEAR_B 72

/* Turned 25 degrees about x and -35 about y, column by column, for
 * glMultMatrixf: the first frame's (see above). */
static const GLfloat FIRST_TURN[16] = {
    0.81915204f, -0.24240388f, 0.51983679f, 0.0f, 0.0f, 0.90630779f, 0.42261826f, 0.0f,
    -0.57357644f, -0.34618861f, 0.74240388f, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f,
};

/* The cube: 6 faces of 4 corners, each corner its position, normal
 * and colour - the face's colour, a corner lighter or darker, so
 * smooth shading shows across a face as well as the light. */
static GLfloat positions[24][3], normals[24][3], colours[24][3];

static void make_cube(void)
{
    /* Each face: its normal's axis and sign, and its colour. */
    static const struct { int axis; float sign; float colour[3]; } faces[6] = {
        {0, 1.0f, {0.90f, 0.30f, 0.25f}}, {0, -1.0f, {0.25f, 0.75f, 0.35f}},
        {1, 1.0f, {0.30f, 0.45f, 0.95f}}, {1, -1.0f, {0.95f, 0.80f, 0.20f}},
        {2, 1.0f, {0.85f, 0.35f, 0.85f}}, {2, -1.0f, {0.25f, 0.80f, 0.85f}},
    };
    /* The corners of a face, counter-clockwise seen from outside, in
     * the two axes that are not its normal's. */
    static const float corners[4][2] = {{-1, -1}, {1, -1}, {1, 1}, {-1, 1}};
    static const float shade[4] = {1.0f, 0.85f, 0.7f, 0.85f};
    for (int f = 0; f < 6; f++) {
        int a = faces[f].axis, u = (a + 1) % 3, v = (a + 2) % 3;
        for (int c = 0; c < 4; c++) {
            int i = f * 4 + c;
            /* Seen from the minus side the turn is the other way. */
            float cu = corners[c][0], cv = faces[f].sign > 0 ? corners[c][1] : -corners[c][1];
            positions[i][a] = faces[f].sign;
            positions[i][u] = cu;
            positions[i][v] = cv;
            normals[i][a] = faces[f].sign;
            normals[i][u] = 0.0f;
            normals[i][v] = 0.0f;
            for (int k = 0; k < 3; k++)
                colours[i][k] = faces[f].colour[k] * shade[c];
        }
    }
}

/* Where the light comes from: above, to the right, toward the viewer
 * (w 0: a direction, as the sun's). */
static const GLfloat LIGHT_FROM[4] = {0.4f, 0.7f, 1.0f, 0.0f};

/* What every frame keeps: the light, the material, the arrays. */
static void setup(void)
{
    static const GLfloat ambient[4] = {0.25f, 0.25f, 0.25f, 1.0f};
    static const GLfloat diffuse[4] = {0.8f, 0.8f, 0.8f, 1.0f};
    static const GLfloat none[4] = {0.0f, 0.0f, 0.0f, 1.0f};
    make_cube();
    glClearColor(CLEAR_R / 255.0f, CLEAR_G / 255.0f, CLEAR_B / 255.0f, 1.0f);
    glEnable(GL_DEPTH_TEST);
    glEnable(GL_CULL_FACE);
    glShadeModel(GL_SMOOTH);
    glEnable(GL_LIGHTING);
    glEnable(GL_LIGHT0);
    glLightfv(GL_LIGHT0, GL_AMBIENT, ambient);
    glLightfv(GL_LIGHT0, GL_DIFFUSE, diffuse);
    glLightfv(GL_LIGHT0, GL_SPECULAR, none);
    glMaterialfv(GL_FRONT_AND_BACK, GL_SPECULAR, none);
    glEnable(GL_COLOR_MATERIAL);
    glColorMaterial(GL_FRONT_AND_BACK, GL_AMBIENT_AND_DIFFUSE);
    glEnableClientState(GL_VERTEX_ARRAY);
    glEnableClientState(GL_NORMAL_ARRAY);
    glEnableClientState(GL_COLOR_ARRAY);
    glVertexPointer(3, GL_FLOAT, 0, positions);
    glNormalPointer(GL_FLOAT, 0, normals);
    glColorPointer(3, GL_FLOAT, 0, colours);
}

/* The projection for a window `width` x `height`: 2.5 units of height
 * each way at the cube's distance, whatever the shape. */
static void project(uint32_t width, uint32_t height)
{
    float aspect = (float)width / (float)height;
    glMatrixMode(GL_PROJECTION);
    glLoadIdentity();
    glFrustum(-0.5 * aspect, 0.5 * aspect, -0.5, 0.5, 1.0, 20.0);
    glMatrixMode(GL_MODELVIEW);
}

/* Frame `n`: the first (0) turned by FIRST_TURN alone, the later ones
 * turning further about a slanted axis. */
static void draw(unsigned long n)
{
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
    glLoadIdentity();
    /* The light's direction is taken in eye space (GL transforms it by
     * the modelview at this call): set before the turn, it stays put
     * while the cube turns under it. */
    glLightfv(GL_LIGHT0, GL_POSITION, LIGHT_FROM);
    glTranslatef(0.0f, 0.0f, -5.0f);
    glMultMatrixf(FIRST_TURN);
    if (n > 0)
        glRotatef((float)(n % 360) * 2.0f, 0.3f, 1.0f, 0.2f);
    glDrawArrays(GL_QUADS, 0, 24);
}

static uint64_t fnv1a(uint64_t hash, const unsigned char *bytes, size_t count)
{
    for (size_t i = 0; i < count; i++) {
        hash ^= bytes[i];
        hash *= 0x100000001b3ull;
    }
    return hash;
}

/* The picture's hash: its rows' bytes, `width` pixels each (a window's
 * stride may be longer). */
static uint64_t picture_hash(const uint32_t *pixels, uint32_t width, uint32_t height, size_t stride)
{
    uint64_t hash = 0xcbf29ce484222325ull;
    for (uint32_t y = 0; y < height; y++)
        hash = fnv1a(hash, (const unsigned char *)(pixels + (size_t)y * stride), (size_t)width * 4);
    return hash;
}

static long long now_us(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (long long)t.tv_sec * 1000000 + t.tv_nsec / 1000;
}

static int fail(const char *what)
{
    say_at(1, "FAIL: %s", what);
    return 1;
}

/* No window: drawn into memory (OSMESA_BGRA, as a window's). */
static int headless(const char *file, long frames)
{
    uint32_t *picture = calloc((size_t)WIDTH * HEIGHT, 4);
    if (picture == NULL)
        return fail("no memory for the picture");
    long long started = now_us();
    OSMesaContext context = OSMesaCreateContextExt(OSMESA_BGRA, 16, 0, 0, NULL);
    if (context == NULL)
        return fail("OSMesaCreateContextExt gave no context");
    if (!OSMesaMakeCurrent(context, picture, GL_UNSIGNED_BYTE, WIDTH, HEIGHT))
        return fail("OSMesaMakeCurrent refused the picture");
    OSMesaPixelStore(OSMESA_Y_UP, 0);
    glViewport(0, 0, WIDTH, HEIGHT);
    setup();
    project(WIDTH, HEIGHT);
    long long made = now_us();
    draw(0);
    glFinish();
    long long first = now_us();
    if (glGetError() != GL_NO_ERROR)
        return fail("glGetError says an error");
    say("headless %dx%d: first frame hash %016llx", WIDTH, HEIGHT,
        (unsigned long long)picture_hash(picture, WIDTH, HEIGHT, WIDTH));
    if (file != NULL) {
        FILE *out = fopen(file, "wb");
        if (out == NULL)
            return fail("cannot write the picture's file");
        fprintf(out, "P6\n%d %d\n255\n", WIDTH, HEIGHT);
        for (size_t i = 0; i < (size_t)WIDTH * HEIGHT; i++) {
            unsigned char rgb[3] = {(unsigned char)(picture[i] >> 16), (unsigned char)(picture[i] >> 8),
                                    (unsigned char)picture[i]};
            fwrite(rgb, 1, 3, out);
        }
        fclose(out);
    }
    if (frames > 0) {
        long long start = now_us();
        for (long n = 1; n <= frames; n++) {
            draw((unsigned long)n);
            glFinish();
        }
        long long took = now_us() - start;
        say("headless: context %lld us, first frame %lld us; %ld frames, %dx%d: %lld us a frame (%lld a second)",
            made - started, first - made, frames, WIDTH, HEIGHT, took / frames,
            took > 0 ? frames * 1000000LL / took : 0);
    }
    OSMesaDestroyContext(context);
    free(picture);
    say("ok");
    return 0;
}

#ifdef __TAAJ__
/* The timing line (window-frames-1): `frames` drawn since `since`
 * (us), `spent` us of it drawing; the display's answers since the stats
 * were last reset (taaj_window_frame_stats_reset, at the same time).
 * "presented" counts the frames given to the display, "shown" those it
 * said it drew - the two differ when frames are drawn over unseen. */
static void timed(const char *how, long frames, uint32_t width, uint32_t height, long long spent, long long since,
                  taaj_glwindow *gw)
{
    long long wall = now_us() - since;
    struct taaj_window_frame_stats now;
    taaj_window_frame_stats(taaj_glwindow_window(gw), &now);
    unsigned long long shown = now.shown, discarded = now.discarded;
    long long mean = now.measured > 0 ? (long long)(now.latency_total_ns / now.measured / 1000) : 0;
    say("%s%ld frames, %ux%u: %lld us a frame drawn (%lld a second), %lld frames a second presented, "
        "%lld shown (%llu shown, %llu discarded); present to screen %lld us, longest %llu us",
        how, frames, width, height, spent / frames, spent > 0 ? frames * 1000000LL / spent : 0,
        wall > 0 ? frames * 1000000LL / wall : 0, wall > 0 ? (long long)shown * 1000000LL / wall : 0, shown, discarded,
        mean, (unsigned long long)now.latency_max_ns / 1000);
}

/* In a window, until it is closed. */
static int windowed(uint32_t width, uint32_t height, int still, long frames, int tick)
{
    long long started = now_us();
    taaj_glwindow *gw = taaj_glwindow_open("glspin", width, height, 16);
    if (gw == NULL) {
        char why[65];
        taaj_window_refused(why, sizeof why);
        say_at(1, "FAIL: no window (errno %d, \"%s\")", errno, why);
        return 1;
    }
    taaj_window_pace_by_tick(taaj_glwindow_window(gw), tick);
    setup();
    project(width, height);
    long long made = now_us();
    draw(0);
    taaj_glwindow_present(gw);
    long long first = now_us();
    if (glGetError() != GL_NO_ERROR)
        return fail("glGetError says an error");
    size_t stride;
    GLenum layout;
    const uint32_t *frame = taaj_glwindow_frame(gw, &stride, &layout);
    say("window %ux%u, %s: first frame hash %016llx%s (window and context %lld us, first frame %lld us)",
        width, height, taaj_glwindow_direct(gw) ? "drawn into the window's pixels" : "drawn apart and converted",
        (unsigned long long)picture_hash(frame, width, height, stride), layout == OSMESA_BGRA ? "" : " (RGBA)",
        made - started, first - made);

    int going = !still;
    if (still)
        say("still: g goes on");
    unsigned long n = 0;
    long counted = 0;
    long long spent = 0, since = 0;
    /* Whether the display last said a frame was not seen (minimised):
     * each change said once, for the boot test. */
    int unseen = 0;
    for (;;) {
        struct taaj_window_event e;
        int got;
        /* Events until the next frame is due - or, still, until one
         * comes. */
        while ((got = taaj_glwindow_event(gw, &e, going ? taaj_glwindow_until_frame(gw) : -1)) == 1) {
            if (e.kind == TAAJ_WINDOW_CLOSE)
                goto closed;
            if (e.kind == TAAJ_WINDOW_KEY && e.u.key.length > 0) {
                unsigned char key = e.u.key.bytes[0];
                if (key == 'q' || (key == 0x1b && e.u.key.length == 1))
                    goto closed;
                if (key == 'g' && !going) {
                    going = 1;
                    say("turning");
                    since = now_us();
                    taaj_window_frame_stats_reset(taaj_glwindow_window(gw));
                }
                /* The pacing before window-frames-1, timed again, to
                 * compare in the same boot. */
                if (key == 't' && going && !tick) {
                    tick = 1;
                    taaj_window_pace_by_tick(taaj_glwindow_window(gw), 1);
                    say("paced by the tick");
                    counted = 0;
                    spent = 0;
                    since = now_us();
                    /* The longest of this stretch only, not of the
                     * minimised one before (window-frames-1's Bugs 1). */
                    taaj_window_frame_stats_reset(taaj_glwindow_window(gw));
                }
            }
            if (e.kind == TAAJ_WINDOW_SHOWN) {
                if (e.u.shown.outcome == TAAJ_WINDOW_FRAME_THROTTLED && !unseen) {
                    unseen = 1;
                    say("not seen: the display answers its frames throttled");
                } else if (e.u.shown.outcome == TAAJ_WINDOW_FRAME_ON_SCREEN && unseen) {
                    unseen = 0;
                    say("seen again: its frames shown");
                }
            }
            if (e.kind == TAAJ_WINDOW_RESIZE) {
                taaj_glwindow_size(gw, &width, &height);
                project(width, height);
                say("resized %ux%u", width, height);
                if (!going) { /* the still frame, at the new size */
                    draw(n);
                    taaj_glwindow_present(gw);
                }
            }
        }
        if (got < 0) {
            say("the display has gone, or the window could not be resized");
            taaj_glwindow_close(gw);
            return 2;
        }
        if (!going)
            continue;
        long long start = now_us();
        draw(++n);
        if (taaj_glwindow_present(gw) != 0) {
            taaj_glwindow_close(gw);
            return fail("a frame could not be presented");
        }
        spent += now_us() - start;
        if (++counted == frames)
            timed(tick ? "paced by the tick: " : "", frames, width, height, spent, since, gw);
    }
closed:
    taaj_glwindow_close(gw);
    say("closed");
    return 0;
}
#endif

int main(int argc, char **argv)
{
#ifdef __TAAJ__
    /* Its lines say whose they are: "[glspin] ...". */
    openlog(NAME, 0, LOG_USER);
#endif
    int still = 0, bad = 0, tick = 0;
    long frames = 0;
    unsigned width = WIDTH, height = HEIGHT;
    const char *file = NULL;
    int window = 1;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--still") == 0)
            still = 1;
        else if (strcmp(argv[i], "--tick") == 0)
            tick = 1;
        else if (strcmp(argv[i], "--headless") == 0)
            window = 0;
        else if (strcmp(argv[i], "--frames") == 0 && i + 1 < argc)
            frames = strtol(argv[++i], NULL, 10);
        else if (strcmp(argv[i], "--size") == 0 && i + 1 < argc && sscanf(argv[i + 1], "%ux%u", &width, &height) == 2)
            i++;
        else if (argv[i][0] != '-' && file == NULL)
            file = argv[i];
        else {
            bad = 1;
            break;
        }
    }
    if (bad || frames < 0 || width == 0 || height == 0) {
        fprintf(stderr, "usage: glspin [--still] [--frames N] [--size WxH] [--tick]\n"
                        "       glspin --headless [--frames N] [FILE.ppm]\n");
        return 2;
    }
    if (!window)
        return headless(file, frames);
#ifdef __TAAJ__
    return windowed(width, height, still, frames, tick);
#else
    (void)still;
    (void)tick;
    fprintf(stderr, "glspin: no windows on this system: glspin --headless\n");
    return 2;
#endif
}
