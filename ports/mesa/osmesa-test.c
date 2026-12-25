/* osmesa-test.c - Mesa's first picture on TheTaaJ (ports/mesa, K230,
 * mesa-1): a triangle drawn by OpenGL into memory, through OSMesa and
 * gallium's softpipe, and its pixels checked.
 *
 *   osmesa-test [FILE.ppm]
 *
 * Draws a 64x64 picture: cleared to dark blue, then one triangle with a
 * red, a green and a blue corner, its colours blended across it (GL's
 * smooth shading), by the compatibility profile's glBegin/glEnd - the
 * smallest program that runs Mesa's whole path: the GL API, the state
 * tracker, the GLSL compiler and NIR (Mesa makes shaders for the fixed
 * function), the draw module and softpipe's rasteriser.
 *
 * Then checks:
 *   - what the context says it is (GL_RENDERER is softpipe);
 *   - pixels that are the same whoever drew them: the corners are the
 *     clear colour, the middle of the triangle is not, and the pixel
 *     at a corner of the triangle is nearly that corner's colour;
 *   - the whole picture's FNV-1a hash, against the one the same Mesa
 *     (25.0.7, the same options) built for Linux gives on the host
 *     (EXPECTED_HASH below, from `make mesa-host`: tools/build-mesa.sh
 *     host). A difference there with the other checks
 *     passing means TheTaaJ's Mesa computes differently - a libc
 *     difference (its maths), or the compiler's - and is a failure.
 *
 * Says (on TheTaaJ in the system log, mesa-3) what it drew, then
 * "[osmesa-test] ok" - or the first check that failed - and exits 0 or
 * 1. With FILE, also writes
 * the picture there as a binary PPM, to look at. */

#include <GL/gl.h>
#include <GL/osmesa.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef __TAAJ__
#include <syslog.h>
#endif

#define SIZE 64

#define NAME "osmesa-test"

/* What it says: on TheTaaJ, lines of the system log (syslog's
 * "[osmesa-test] ..."), which `log` shows and the boot test reads on every
 * machine - a program's standard output reaches the log only where the
 * screen is not the log (taaj::LOG_IS_SCREEN: on the PC, not on
 * AArch64), so the AArch64 boot, with a screen for glspin's window
 * (mesa-3), saw none of it. Elsewhere (the host), standard output. A
 * failure is an error line ("[osmesa-test] error: FAIL: ..."). */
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

/* Mesa 25.0.7's softpipe for Linux on x86_64 (make mesa-host,
 * 2026-12-24): "softpipe, 3.3 (Compatibility Profile) Mesa 25.0.7:
 * 64x64, 1152 pixels of the triangle". */
#define EXPECTED_HASH 0xa8574d7c2aa91e15ull

static uint64_t fnv1a(const unsigned char *bytes, size_t count)
{
    uint64_t hash = 0xcbf29ce484222325ull;
    for (size_t i = 0; i < count; i++) {
        hash ^= bytes[i];
        hash *= 0x100000001b3ull;
    }
    return hash;
}

/* The pixel at (x, y), y counted from the top as in the PPM (OSMesa's
 * rows are GL's, from the bottom: OSMESA_Y_UP is turned off below). */
static const unsigned char *pixel(const unsigned char *picture, int x, int y)
{
    return picture + ((size_t)y * SIZE + (size_t)x) * 4;
}

static int fail(const char *what)
{
    say_at(1, "FAIL: %s", what);
    return 1;
}

/* Microseconds on the monotonic clock: the timing line (mesa-2). */
static long long now_us(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (long long)t.tv_sec * 1000000 + t.tv_nsec / 1000;
}

/* The frame: cleared, the triangle drawn, finished. */
static void draw(void)
{
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
    /* GL's y is up: (8, 8) is near the picture's bottom left. */
    glBegin(GL_TRIANGLES);
    glColor3f(1.0f, 0.0f, 0.0f);
    glVertex2f(8.0f, 8.0f);
    glColor3f(0.0f, 1.0f, 0.0f);
    glVertex2f(56.0f, 8.0f);
    glColor3f(0.0f, 0.0f, 1.0f);
    glVertex2f(32.0f, 56.0f);
    glEnd();
    glFinish();
}

/* Frames drawn again after the checks, to time one (the first frame
 * also compiles the fixed function's shaders). */
#define TIMED_FRAMES 50

static int near(const unsigned char *p, int r, int g, int b)
{
    return abs(p[0] - r) <= 24 && abs(p[1] - g) <= 24 && abs(p[2] - b) <= 24;
}

int main(int argc, char **argv)
{
#ifdef __TAAJ__
    /* Its lines say whose they are: "[osmesa-test] ...". */
    openlog(NAME, 0, LOG_USER);
#endif
    static unsigned char picture[SIZE * SIZE * 4];
    long long started = now_us();
    OSMesaContext context = OSMesaCreateContextExt(OSMESA_RGBA, 16, 0, 0, NULL);
    if (context == NULL)
        return fail("OSMesaCreateContextExt gave no context");
    long long created = now_us();
    if (!OSMesaMakeCurrent(context, picture, GL_UNSIGNED_BYTE, SIZE, SIZE))
        return fail("OSMesaMakeCurrent refused the buffer");
    /* Rows from the top, as a picture file has them. */
    OSMesaPixelStore(OSMESA_Y_UP, 0);

    const char *renderer = (const char *)glGetString(GL_RENDERER);
    const char *version = (const char *)glGetString(GL_VERSION);
    if (renderer == NULL || version == NULL)
        return fail("glGetString gave nothing");
    if (strstr(renderer, "softpipe") == NULL)
        return fail("GL_RENDERER is not softpipe");

    long long context_made = now_us();
    glViewport(0, 0, SIZE, SIZE);
    glClearColor(0.0f, 0.0f, 0.25f, 1.0f);
    glMatrixMode(GL_PROJECTION);
    glLoadIdentity();
    glOrtho(0.0, SIZE, 0.0, SIZE, -1.0, 1.0);
    glMatrixMode(GL_MODELVIEW);
    glLoadIdentity();
    glShadeModel(GL_SMOOTH);
    draw();
    long long first_drawn = now_us();
    if (glGetError() != GL_NO_ERROR)
        return fail("glGetError says an error");

    if (argc > 1) {
        FILE *file = fopen(argv[1], "wb");
        if (file == NULL)
            return fail("cannot write the picture's file");
        fprintf(file, "P6\n%d %d\n255\n", SIZE, SIZE);
        for (int y = 0; y < SIZE; y++)
            for (int x = 0; x < SIZE; x++)
                fwrite(pixel(picture, x, y), 1, 3, file);
        fclose(file);
    }

    /* The clear colour: 0.25 is 64 in a byte (63.75, rounded). */
    if (!near(pixel(picture, 0, 0), 0, 0, 64) || !near(pixel(picture, SIZE - 1, 0), 0, 0, 64)
        || !near(pixel(picture, 0, SIZE - 1), 0, 0, 64) || !near(pixel(picture, SIZE - 1, SIZE - 1), 0, 0, 64))
        return fail("a corner of the picture is not the clear colour");
    /* GL (8.5, 8.5) is the picture's row 64 - 9 = 55; (32, 40) is inside,
     * a mix of all three. */
    if (!near(pixel(picture, 9, SIZE - 10), 255, 0, 0))
        return fail("the triangle's bottom left corner is not red");
    if (!near(pixel(picture, 54, SIZE - 10), 0, 255, 0))
        return fail("the triangle's bottom right corner is not green");
    if (!near(pixel(picture, 32, SIZE - 54), 0, 0, 255))
        return fail("the triangle's top corner is not blue");
    const unsigned char *middle = pixel(picture, 32, SIZE - 24);
    if (middle[0] < 40 || middle[1] < 40 || middle[2] < 40)
        return fail("the triangle's middle is not a mix of its corners");

    int drawn = 0;
    for (int i = 0; i < SIZE * SIZE; i++)
        drawn += !near(picture + i * 4, 0, 0, 64);
    uint64_t hash = fnv1a(picture, sizeof picture);
    say("%s, %s: %dx%d, %d pixels of the triangle, hash %016llx", renderer, version, SIZE,
        SIZE, drawn, (unsigned long long)hash);
    if (hash != EXPECTED_HASH)
        return fail("the picture differs from Mesa's on the host");
    /* How long it took, to compare with the same Mesa on Linux: not
     * checked (a slow machine is not a failure), only said. */
    long long timed = now_us();
    for (int i = 0; i < TIMED_FRAMES; i++)
        draw();
    long long done = now_us();
    if (fnv1a(picture, sizeof picture) != hash)
        return fail("a frame drawn again differs from the first");
    /* A second context: the first paid for what happens once in a
     * process (its pages touched for the first time, Mesa's one-time
     * set-up); this one is what a context itself costs. */
    long long second_started = now_us();
    OSMesaContext second = OSMesaCreateContextExt(OSMESA_RGBA, 16, 0, 0, NULL);
    if (second == NULL)
        return fail("a second OSMesaCreateContextExt gave no context");
    long long second_made = now_us();
    OSMesaDestroyContext(second);
    say("times: context %lld us (created %lld, a second created %lld), first frame %lld us, a frame %lld us "
        "(%d drawn)",
        context_made - started, created - started, second_made - second_started, first_drawn - context_made,
        (done - timed) / TIMED_FRAMES, TIMED_FRAMES);
    OSMesaDestroyContext(context);
    say("ok");
    return 0;
}
