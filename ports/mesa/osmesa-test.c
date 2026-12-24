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
 * Prints a line saying what it drew, then "[osmesa-test] ok" - or the
 * first check that failed - and exits 0 or 1. With FILE, also writes
 * the picture there as a binary PPM, to look at. */

#include <GL/gl.h>
#include <GL/osmesa.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SIZE 64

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
    printf("[osmesa-test] FAIL: %s\n", what);
    return 1;
}

static int near(const unsigned char *p, int r, int g, int b)
{
    return abs(p[0] - r) <= 24 && abs(p[1] - g) <= 24 && abs(p[2] - b) <= 24;
}

int main(int argc, char **argv)
{
    static unsigned char picture[SIZE * SIZE * 4];
    OSMesaContext context = OSMesaCreateContextExt(OSMESA_RGBA, 16, 0, 0, NULL);
    if (context == NULL)
        return fail("OSMesaCreateContextExt gave no context");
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

    glViewport(0, 0, SIZE, SIZE);
    glClearColor(0.0f, 0.0f, 0.25f, 1.0f);
    glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT);
    glMatrixMode(GL_PROJECTION);
    glLoadIdentity();
    glOrtho(0.0, SIZE, 0.0, SIZE, -1.0, 1.0);
    glMatrixMode(GL_MODELVIEW);
    glLoadIdentity();
    glShadeModel(GL_SMOOTH);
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
    printf("[osmesa-test] %s, %s: %dx%d, %d pixels of the triangle, hash %016llx\n", renderer, version, SIZE,
           SIZE, drawn, (unsigned long long)hash);
    OSMesaDestroyContext(context);
    if (hash != EXPECTED_HASH)
        return fail("the picture differs from Mesa's on the host");
    printf("[osmesa-test] ok\n");
    return 0;
}
