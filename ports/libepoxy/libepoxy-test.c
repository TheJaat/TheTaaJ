/* libepoxy-test.c - libepoxy's boot test on TheTaaJ (webkit-1;
 * ports/libepoxy).
 *
 * 1. No EGL in a program linked whole: epoxy_has_egl() is false, and
 *    says so without aborting (its constructor ran, so it may dlopen;
 *    the C library refuses the name), before and after everything else.
 * 2. The library names the patch leaves: this program's own file holds
 *    libEGL.so.1, libGLESv2.so.2 and libGLESv1_CM.so.1 as strings, and
 *    none of libGL.so.1, libOpenGL.so.0 or libGLX.so.1 anywhere. All
 *    six are written here encoded, under a key read at run time, so
 *    that the test's own copies cannot be what is found.
 * 3. What needs no GL library, with known answers:
 *    epoxy_extension_in_string; epoxy_gl_version, epoxy_glsl_version,
 *    epoxy_is_desktop_gl, epoxy_has_gl_extension (the GL 2 string and
 *    the GL 3 indexed list), epoxy_egl_version and
 *    epoxy_has_egl_extension - on stand-ins for glGetString,
 *    glGetIntegerv, glGetStringi, eglQueryString, eglQueryContext and
 *    the rest put in epoxy's own pointers, as upstream's gl_version
 *    test does.
 * 4. The dispatch tables, with eglGetProcAddress's stand-in noting the
 *    names asked for: a GLES 3 function in a GLES 3 context, an
 *    extension's name (glBindVertexArrayOES) chosen for the core name in
 *    a GLES 2 context with the extension, a GL 4.3 function in a desktop
 *    context; each call reaches the function given, asked for once, and
 *    epoxy's pointer is it afterwards. Four threads resolve and call one
 *    function at once.
 * 5. What must abort (design section 5's "a missed path shows"), each
 *    in a copy of this program (epoxy-child, so that the boot's log
 *    tells its ends from this one's), its standard error kept in a
 *    file: an EGL call and glGetString with no stand-ins name
 *    libEGL.so.1 and the C library's refusal; a GLES 2 function in a
 *    GLES context names libGLESv2.so.2, a GLES 1 one libGLESv1_CM.so.1;
 *    a GL 1.0 function in a desktop context says TheTaaJ has no desktop
 *    OpenGL; a desktop-only function in a GLES context has no provider;
 *    a GL_VERSION that cannot be read. Each must end by SIGABRT with
 *    exactly its message. The runner's own checks: a case that calls
 *    nothing exits 0 with nothing said, an unknown one exits 2.
 * 6. Upstream's four tests that need no display (headerguards,
 *    miscdefines, khronos_typedefs, gl_version), each required to exit
 *    with 0. */
#define PORT_TEST "libepoxy-test"
#include "port-test.h"

#include <epoxy/egl.h>
#include <epoxy/gl.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

/* ---- stand-ins for the GL and EGL calls epoxy's own code makes ---- */

static const char *gl_version_string, *glsl_version_string, *gl_extensions_string;
static const char *const *gl_extension_list;
static int gl_extension_count;
static EGLint context_api = EGL_NONE, context_version;
static const char *egl_version_string, *egl_display_extensions, *egl_client_extensions;
#define DISPLAY ((EGLDisplay)0x1000)
#define CONTEXT ((EGLContext)0x2000)

static const GLubyte *EPOXY_CALLSPEC fake_glGetString(GLenum name) {
    switch (name) {
    case GL_VERSION: return (const GLubyte *)gl_version_string;
    case GL_SHADING_LANGUAGE_VERSION: return (const GLubyte *)glsl_version_string;
    case GL_EXTENSIONS: return (const GLubyte *)gl_extensions_string;
    default: return NULL;
    }
}

static void EPOXY_CALLSPEC fake_glGetIntegerv(GLenum name, GLint *value) {
    *value = name == GL_NUM_EXTENSIONS ? gl_extension_count : -1;
}

static const GLubyte *EPOXY_CALLSPEC fake_glGetStringi(GLenum name, GLuint index) {
    if (name != GL_EXTENSIONS || index >= (GLuint)gl_extension_count)
        return NULL;
    return (const GLubyte *)gl_extension_list[index];
}

static EGLDisplay EPOXY_CALLSPEC fake_eglGetCurrentDisplay(void) {
    return context_api == EGL_NONE ? EGL_NO_DISPLAY : DISPLAY;
}
static EGLContext EPOXY_CALLSPEC fake_eglGetCurrentContext(void) {
    return context_api == EGL_NONE ? EGL_NO_CONTEXT : CONTEXT;
}
static EGLint EPOXY_CALLSPEC fake_eglGetError(void) { return EGL_SUCCESS; }

static EGLBoolean EPOXY_CALLSPEC fake_eglQueryContext(EGLDisplay display, EGLContext context, EGLint attribute, EGLint *value) {
    if (context_api == EGL_NONE || display != DISPLAY || context != CONTEXT)
        return EGL_FALSE;
    if (attribute == EGL_CONTEXT_CLIENT_TYPE)
        *value = context_api;
    else if (attribute == EGL_CONTEXT_CLIENT_VERSION)
        *value = context_version;
    else
        return EGL_FALSE;
    return EGL_TRUE;
}

static const char *EPOXY_CALLSPEC fake_eglQueryString(EGLDisplay display, EGLint name) {
    if (name == EGL_VERSION)
        return display == DISPLAY ? egl_version_string : NULL;
    if (name == EGL_EXTENSIONS)
        return display == DISPLAY ? egl_display_extensions : display == EGL_NO_DISPLAY ? egl_client_extensions : NULL;
    return NULL;
}

/* eglGetProcAddress: the names asked for, and the functions given. */
static pthread_mutex_t asked_lock = PTHREAD_MUTEX_INITIALIZER;
static char asked[8][64];
static int asked_count;

static GLuint generated_arrays[4], bound_array;
static GLuint compute_groups[3];
static atomic_int barrier_calls;
static void EPOXY_CALLSPEC our_glGenVertexArrays(GLsizei n, GLuint *arrays) {
    for (GLsizei i = 0; i < n && i < 4; i++)
        arrays[i] = generated_arrays[i] = 700u + (GLuint)i;
}
static void EPOXY_CALLSPEC our_glBindVertexArrayOES(GLuint array) { bound_array = array; }
static void EPOXY_CALLSPEC our_glDispatchCompute(GLuint x, GLuint y, GLuint z) {
    compute_groups[0] = x;
    compute_groups[1] = y;
    compute_groups[2] = z;
}
static void EPOXY_CALLSPEC our_glMemoryBarrier(GLbitfield barriers) {
    if (barriers == GL_ALL_BARRIER_BITS)
        atomic_fetch_add(&barrier_calls, 1);
}

static __eglMustCastToProperFunctionPointerType EPOXY_CALLSPEC fake_eglGetProcAddress(const char *name) {
    pthread_mutex_lock(&asked_lock);
    if (asked_count < 8)
        snprintf(asked[asked_count], sizeof asked[0], "%s", name);
    asked_count++;
    pthread_mutex_unlock(&asked_lock);
    if (strcmp(name, "glGenVertexArrays") == 0)
        return (__eglMustCastToProperFunctionPointerType)our_glGenVertexArrays;
    if (strcmp(name, "glBindVertexArrayOES") == 0)
        return (__eglMustCastToProperFunctionPointerType)our_glBindVertexArrayOES;
    if (strcmp(name, "glDispatchCompute") == 0)
        return (__eglMustCastToProperFunctionPointerType)our_glDispatchCompute;
    if (strcmp(name, "glMemoryBarrier") == 0)
        return (__eglMustCastToProperFunctionPointerType)our_glMemoryBarrier;
    return NULL;
}

static void stand_ins(void) {
    epoxy_glGetString = fake_glGetString;
    epoxy_glGetIntegerv = fake_glGetIntegerv;
    epoxy_glGetStringi = fake_glGetStringi;
    epoxy_eglGetCurrentDisplay = fake_eglGetCurrentDisplay;
    epoxy_eglGetCurrentContext = fake_eglGetCurrentContext;
    epoxy_eglGetError = fake_eglGetError;
    epoxy_eglQueryContext = fake_eglQueryContext;
    epoxy_eglQueryString = fake_eglQueryString;
    epoxy_eglGetProcAddress = fake_eglGetProcAddress;
}

/* A context: its EGL client API (EGL_NONE: none current, so epoxy goes
 * by the version string), client version and GL strings. */
static void context(EGLint api, EGLint version, const char *gl_version, const char *glsl_version) {
    context_api = api;
    context_version = version;
    gl_version_string = gl_version;
    glsl_version_string = glsl_version;
}

/* ---- 2: the names in this program's own file ---- */

/* Each name's bytes XOR the key, which is read at run time (volatile),
 * so the compiler cannot fold a name back into this program. */
static volatile unsigned char key = 0x5a;
static const unsigned char coded_egl[] = {0x36, 0x33, 0x38, 0x1f, 0x1d, 0x16, 0x74, 0x29, 0x35, 0x74, 0x6b};
static const unsigned char coded_gles2[] = {0x36, 0x33, 0x38, 0x1d, 0x16, 0x1f, 0x09, 0x2c, 0x68, 0x74, 0x29, 0x35, 0x74, 0x68};
static const unsigned char coded_gles1[] = {0x36, 0x33, 0x38, 0x1d, 0x16, 0x1f, 0x09, 0x2c, 0x6b,
                                            0x05, 0x19, 0x17, 0x74, 0x29, 0x35, 0x74, 0x6b};
static const unsigned char coded_gl[] = {0x36, 0x33, 0x38, 0x1d, 0x16, 0x74, 0x29, 0x35, 0x74, 0x6b};
static const unsigned char coded_opengl[] = {0x36, 0x33, 0x38, 0x15, 0x2a, 0x3f, 0x34, 0x1d, 0x16, 0x74, 0x29, 0x35, 0x74, 0x6a};
static const unsigned char coded_glx[] = {0x36, 0x33, 0x38, 0x1d, 0x16, 0x02, 0x74, 0x29, 0x35, 0x74, 0x6b};

static void decode(const unsigned char *coded, size_t n, char *out) {
    unsigned char k = key;
    for (size_t i = 0; i < n; i++)
        out[i] = (char)(coded[i] ^ k);
    out[n] = '\0';
}

/* NAME's bytes anywhere in DATA; with whole, only as a string of its
 * own (a NUL before and after). */
static int holds(const char *data, size_t size, const char *name, int whole) {
    size_t n = strlen(name);
    for (size_t i = 0; i + n <= size; i++)
        if (memcmp(data + i, name, n) == 0 &&
            (!whole || ((i == 0 || data[i - 1] == '\0') && (i + n == size || data[i + n] == '\0'))))
            return 1;
    return 0;
}

static void library_names(const char *self) {
    int fd = open(self, O_RDONLY);
    check(fd >= 0);
    if (fd < 0)
        return;
    size_t size = 0, room = 1 << 20;
    char *data = malloc(room);
    check(data != NULL);
    while (data) {
        if (size == room) {
            char *more = realloc(data, room * 2);
            check(more != NULL);
            if (!more) {
                free(data);
                data = NULL;
                break;
            }
            data = more;
            room *= 2;
        }
        ssize_t got = read(fd, data + size, room - size);
        if (got <= 0) {
            check(got == 0);
            break;
        }
        size += (size_t)got;
    }
    close(fd);
    if (!data)
        return;
    check(size > 100000);
    char name[32];
    decode(coded_egl, sizeof coded_egl, name);
    check(strlen(name) == 11 && memcmp(name, "lib", 3) == 0 && name[3] == 'E');
    check(holds(data, size, name, 1));
    decode(coded_gles2, sizeof coded_gles2, name);
    check(strlen(name) == 14 && name[13] == '2');
    check(holds(data, size, name, 1));
    decode(coded_gles1, sizeof coded_gles1, name);
    check(strlen(name) == 17 && name[9] == '_');
    check(holds(data, size, name, 1));
    decode(coded_gl, sizeof coded_gl, name);
    check(strlen(name) == 10 && name[3] == 'G' && name[4] == 'L' && name[5] == '.');
    check(!holds(data, size, name, 0));
    decode(coded_opengl, sizeof coded_opengl, name);
    check(strlen(name) == 14 && memcmp(name + 3, "Open", 4) == 0);
    check(!holds(data, size, name, 0));
    decode(coded_glx, sizeof coded_glx, name);
    check(strlen(name) == 11 && name[5] == 'X');
    check(!holds(data, size, name, 0));
    /* The search finds what only the library holds. */
    check(holds(data, size, "Attempting to dlopen() while in the dynamic linker.\n", 1));
    free(data);
}

/* ---- 3: known answers with no GL library ---- */

static void strings(void) {
    check(epoxy_extension_in_string("GL_OES_a GL_OES_ab GL_EXT_c", "GL_OES_ab"));
    check(epoxy_extension_in_string("GL_OES_a GL_OES_ab GL_EXT_c", "GL_OES_a"));
    check(epoxy_extension_in_string("GL_OES_a GL_OES_ab GL_EXT_c", "GL_EXT_c"));
    check(!epoxy_extension_in_string("GL_OES_ab GL_EXT_c", "GL_OES_a"));
    check(!epoxy_extension_in_string("GL_OES_a GL_OES_ab GL_EXT_c", "GL_EXT"));
    check(!epoxy_extension_in_string("GL_OES_a GL_OES_abc", "GL_OES_ab"));
    check(epoxy_extension_in_string("GL_OES_abc GL_OES_ab", "GL_OES_ab"));
    check(!epoxy_extension_in_string("", "GL_OES_a"));
    check(!epoxy_extension_in_string(NULL, "GL_OES_a"));
    check(!epoxy_extension_in_string("GL_OES_a", NULL));
}

static void versions(void) {
    context(EGL_NONE, 0, "OpenGL ES 3.2 Mesa 25.0.7", "OpenGL ES GLSL ES 3.20");
    check(epoxy_gl_version() == 32);
    check(epoxy_glsl_version() == 320);
    check(!epoxy_is_desktop_gl());
    context(EGL_NONE, 0, "4.6 (Core Profile) Mesa 25.0.7", "4.60");
    check(epoxy_gl_version() == 46);
    check(epoxy_glsl_version() == 460);
    check(epoxy_is_desktop_gl());
    context(EGL_NONE, 0, "OpenGL ES 2.0 Mesa 25.0.7", "OpenGL ES GLSL ES 1.00");
    check(epoxy_gl_version() == 20);
    check(epoxy_glsl_version() == 100);
    check(!epoxy_is_desktop_gl());
    /* The EGL context's client API wins over the string. */
    context(EGL_OPENGL_ES_API, 3, "3.1 (looks desktop)", "3.10");
    check(!epoxy_is_desktop_gl());
    check(epoxy_gl_version() == 31);
    context(EGL_OPENGL_API, 0, "OpenGL ES 3.0 (looks ES)", "OpenGL ES GLSL ES 3.00");
    check(epoxy_is_desktop_gl());
    /* No string: version 0 (and desktop, as upstream reads a glBegin). */
    context(EGL_NONE, 0, NULL, NULL);
    check(epoxy_gl_version() == 0);
    check(epoxy_is_desktop_gl());
    /* Before GL 2.0, GLSL only with the extension. */
    context(EGL_NONE, 0, "1.5 Mesa", "1.10");
    gl_extensions_string = "GL_ARB_multitexture";
    check(epoxy_gl_version() == 15);
    check(epoxy_glsl_version() == 0);
    gl_extensions_string = "GL_ARB_multitexture GL_ARB_shading_language_100";
    check(epoxy_glsl_version() == 110);
}

static void gl_extensions(void) {
    /* Before GL 3: the one string. */
    context(EGL_OPENGL_ES_API, 2, "OpenGL ES 2.0 Mesa", "OpenGL ES GLSL ES 1.00");
    gl_extensions_string = "GL_OES_vertex_array_object GL_OES_rgb8_rgba8 GL_EXT_texture_format_BGRA8888";
    check(epoxy_has_gl_extension("GL_OES_vertex_array_object"));
    check(epoxy_has_gl_extension("GL_EXT_texture_format_BGRA8888"));
    check(!epoxy_has_gl_extension("GL_OES_rgb8"));
    check(!epoxy_has_gl_extension("GL_ARB_vertex_array_object"));
    gl_extensions_string = NULL;
    check(!epoxy_has_gl_extension("GL_OES_vertex_array_object"));
    /* GL 3 and later: the indexed list, each matched whole; the string
     * is not read. */
    static const char *const list[] = {"GL_EXT_color_buffer_float", "GL_OES_texture_float_linear", "GL_KHR_debug"};
    gl_extension_list = list;
    gl_extension_count = 3;
    gl_extensions_string = "GL_ARB_not_read_in_gl_3";
    context(EGL_OPENGL_ES_API, 3, "OpenGL ES 3.2 Mesa", "OpenGL ES GLSL ES 3.20");
    check(epoxy_has_gl_extension("GL_KHR_debug"));
    check(epoxy_has_gl_extension("GL_EXT_color_buffer_float"));
    check(!epoxy_has_gl_extension("GL_OES_texture_float"));
    check(!epoxy_has_gl_extension("GL_ARB_not_read_in_gl_3"));
    gl_extension_count = 0;
    check(!epoxy_has_gl_extension("GL_KHR_debug"));
}

static void egl(void) {
    context(EGL_OPENGL_ES_API, 3, "OpenGL ES 3.2 Mesa", "OpenGL ES GLSL ES 3.20");
    egl_version_string = "1.5 Mesa 25.0.7";
    check(epoxy_egl_version(DISPLAY) == 15);
    egl_version_string = "1.4";
    check(epoxy_egl_version(DISPLAY) == 14);
    check(epoxy_egl_version((EGLDisplay)0x3000) == 0); /* no string */
    egl_display_extensions = "EGL_KHR_image_base EGL_KHR_surfaceless_context";
    egl_client_extensions = "EGL_EXT_platform_base EGL_KHR_client_get_all_proc_addresses";
    check(epoxy_has_egl_extension(DISPLAY, "EGL_KHR_surfaceless_context"));
    check(epoxy_has_egl_extension(DISPLAY, "EGL_EXT_platform_base")); /* the client's */
    check(!epoxy_has_egl_extension(DISPLAY, "EGL_KHR_image"));
    check(epoxy_has_egl_extension(EGL_NO_DISPLAY, "EGL_KHR_client_get_all_proc_addresses"));
    check(!epoxy_has_egl_extension(EGL_NO_DISPLAY, "EGL_KHR_image_base"));
}

/* ---- 4: the dispatch tables ---- */

static int asked_for(int from, const char *name) {
    pthread_mutex_lock(&asked_lock);
    int found = 0;
    for (int i = from; i < asked_count && i < 8; i++)
        found |= strcmp(asked[i], name) == 0;
    pthread_mutex_unlock(&asked_lock);
    return found;
}

static void *barrier_thread(void *unused) {
    (void)unused;
    for (int i = 0; i < 1000; i++)
        glMemoryBarrier(GL_ALL_BARRIER_BITS);
    return NULL;
}

static void dispatch(void) {
    /* A GLES 3 function in a GLES 3 context, without the ARB
     * extension: libGLESv2 cannot be opened (not fatal for GLES 3's
     * functions), so eglGetProcAddress, by its own name. */
    static const char *const es3[] = {"GL_OES_vertex_array_object"};
    gl_extension_list = es3;
    gl_extension_count = 1;
    context(EGL_OPENGL_ES_API, 3, "OpenGL ES 3.0 Mesa", "OpenGL ES GLSL ES 3.00");
    int from = asked_count;
    GLuint arrays[2] = {0, 0};
    glGenVertexArrays(2, arrays);
    check(arrays[0] == 700 && arrays[1] == 701 && generated_arrays[1] == 701);
    check(asked_count == from + 1 && asked_for(from, "glGenVertexArrays"));
    check(epoxy_glGenVertexArrays == our_glGenVertexArrays);
    /* Once resolved, no more lookups. */
    glGenVertexArrays(1, arrays);
    check(asked_count == from + 1);

    /* GLES 2 with the OES extension: the core name gives the
     * extension's function, by the extension's name. */
    context(EGL_OPENGL_ES_API, 2, "OpenGL ES 2.0 Mesa", "OpenGL ES GLSL ES 1.00");
    gl_extensions_string = "GL_OES_vertex_array_object GL_OES_rgb8_rgba8";
    from = asked_count;
    glBindVertexArray(42);
    check(bound_array == 42);
    check(asked_count == from + 1 && asked_for(from, "glBindVertexArrayOES"));
    check(!asked_for(from, "glBindVertexArray"));
    check(epoxy_glBindVertexArray == our_glBindVertexArrayOES);

    /* A GL 4.3 function in a desktop 4.6 context: past GL 1.2, core
     * functions come from eglGetProcAddress, never a desktop library. */
    context(EGL_OPENGL_API, 0, "4.6 (Core Profile) Mesa 25.0.7", "4.60");
    gl_extension_count = 0;
    from = asked_count;
    glDispatchCompute(3, 5, 7);
    check(compute_groups[0] == 3 && compute_groups[1] == 5 && compute_groups[2] == 7);
    check(asked_count == from + 1 && asked_for(from, "glDispatchCompute"));

    /* Four threads resolve one function at once and call it. */
    from = asked_count;
    pthread_t threads[4];
    int started = 0;
    for (int i = 0; i < 4; i++)
        started += pthread_create(&threads[started], NULL, barrier_thread, NULL) == 0;
    check(started == 4);
    for (int i = 0; i < started; i++)
        pthread_join(threads[i], NULL);
    check(atomic_load(&barrier_calls) == 1000 * started);
    check(asked_count > from && asked_count <= from + 4 && asked_for(from, "glMemoryBarrier"));
    check(epoxy_glMemoryBarrier == our_glMemoryBarrier);
}

/* ---- 5: what must abort, in a child ---- */

/* The child's cases: each sets up what it needs and calls. */
static int child(const char *which) {
    if (strcmp(which, "nothing") == 0)
        return 0;
    if (strcmp(which, "egl") == 0) {
        (void)eglGetCurrentDisplay();
        return 0;
    }
    if (strcmp(which, "bootstrap") == 0) {
        (void)glGetString(GL_VERSION);
        return 0;
    }
    stand_ins();
    if (strcmp(which, "gles2") == 0) {
        context(EGL_OPENGL_ES_API, 3, "OpenGL ES 3.0 Mesa", "OpenGL ES GLSL ES 3.00");
        (void)glCreateShader(GL_VERTEX_SHADER);
    } else if (strcmp(which, "gles1") == 0) {
        context(EGL_OPENGL_ES_API, 1, "OpenGL ES-CM 1.1 Mesa", NULL);
        glAlphaFuncx(GL_ALWAYS, 0);
    } else if (strcmp(which, "desktop") == 0) {
        context(EGL_OPENGL_API, 0, "4.6 (Core Profile) Mesa 25.0.7", "4.60");
        glClear(GL_COLOR_BUFFER_BIT);
    } else if (strcmp(which, "provider") == 0) {
        context(EGL_OPENGL_ES_API, 3, "OpenGL ES 3.2 Mesa", "OpenGL ES GLSL ES 3.20");
        glClearDepth(1.0);
    } else if (strcmp(which, "version") == 0) {
        context(EGL_NONE, 0, "OpenGL ES 3", NULL);
        (void)epoxy_gl_version();
    } else {
        return 2;
    }
    return 0;
}

/* `epoxy-child child WHICH`, its standard error into epoxy-child.err:
 * with MESSAGE, it must end by SIGABRT with exactly MESSAGE said; with
 * none, exit with CODE and say nothing. */
static void run_child(const char *which, const char *message, int code) {
    char *args[] = {"epoxy-child", "child", (char *)which, NULL};
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 2, "epoxy-child.err", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    pid_t pid;
    int started = posix_spawn(&pid, "./epoxy-child", &actions, NULL, args, environ) == 0;
    posix_spawn_file_actions_destroy(&actions);
    check(started);
    if (!started)
        return;
    int status = 0;
    check(waitpid(pid, &status, 0) == pid);
    char said[512] = "";
    int fd = open("epoxy-child.err", O_RDONLY);
    check(fd >= 0);
    if (fd >= 0) {
        ssize_t got = read(fd, said, sizeof said - 1);
        check(got >= 0);
        said[got > 0 ? got : 0] = '\0';
        close(fd);
    }
    int ok;
    if (message)
        ok = WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT && strcmp(said, message) == 0;
    else
        ok = WIFEXITED(status) && WEXITSTATUS(status) == code && said[0] == '\0';
    if (!check(ok))
        printf("libepoxy-test: epoxy-child %s: status %#x, said \"%s\"\n", which, status, said);
}

#define NO_LOAD "dlopen: this program is linked whole - it holds no shared objects, and cannot load one"

static void must_abort(void) {
    run_child("nothing", NULL, 0);
    run_child("no-such-case", NULL, 2);
    run_child("egl", "Couldn't open libEGL.so.1: " NO_LOAD "\n", 0);
    run_child("bootstrap", "Couldn't open libEGL.so.1: " NO_LOAD "\n", 0);
    run_child("gles2", "Couldn't open libGLESv2.so.2: " NO_LOAD "\n", 0);
    run_child("gles1", "Couldn't open libGLESv1_CM.so.1: " NO_LOAD "\n", 0);
    run_child("desktop", "Couldn't open a desktop OpenGL library: TheTaaJ has none (only EGL and OpenGL ES)\n", 0);
    run_child("provider", "No provider of glClearDepth found.  Requires one of:\n    Desktop OpenGL 1.0\n", 0);
    run_child("version", "Unable to interpret GL_VERSION string: 3\n", 0);
    check(unlink("epoxy-child.err") == 0);
}

/* ---- 6: upstream's tests ---- */

static void upstream(void) {
    static const char *const tests[] = {"headerguards", "miscdefines", "khronos_typedefs", "gl_version"};
    for (size_t i = 0; i < sizeof tests / sizeof tests[0]; i++) {
        char path[64];
        snprintf(path, sizeof path, "./%s", tests[i]);
        char *args[] = {(char *)tests[i], NULL};
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_addopen(&actions, 1, "upstream.out", O_WRONLY | O_CREAT | O_APPEND, 0644);
        posix_spawn_file_actions_adddup2(&actions, 1, 2);
        pid_t pid;
        int started = posix_spawn(&pid, path, &actions, NULL, args, environ) == 0;
        posix_spawn_file_actions_destroy(&actions);
        int status = -1;
        if (started && waitpid(pid, &status, 0) != pid)
            status = -1;
        if (!check(started && status != -1 && WIFEXITED(status) && WEXITSTATUS(status) == 0))
            printf("libepoxy-test: upstream %s: status %#x\n", tests[i], status);
    }
}

int main(int argc, char **argv) {
    if (argc == 3 && strcmp(argv[1], "child") == 0)
        return child(argv[2]);
    port_start();
    check(!epoxy_has_egl());
    check(!epoxy_has_egl()); /* and again, the handle still none */
    library_names(argc > 0 && argv[0] ? argv[0] : "libepoxy-test");
    strings();
    stand_ins();
    versions();
    gl_extensions();
    egl();
    dispatch();
    /* Still no EGL: epoxy_has_egl opens the library itself. */
    check(!epoxy_has_egl());
    must_abort();
    upstream();
    return port_done();
}
