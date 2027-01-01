/* glib-test.c - GLib's boot test on TheTaaJ (webkit-1; ports/glib).
 *
 * 1. Upstream's own suites: every glib/tests and gobject/tests program
 *    built for TheTaaJ (tools/build-glib.sh) is run with --tap; it must
 *    exit with 0, fail nothing, and pass and skip the numbers pinned
 *    here (the same on both machines). The few test cases TheTaaJ
 *    cannot have are skipped by name (-s), each with its reason below.
 * 2. TheTaaJ's choices (ports/glib/glib.patch): DNS record lookups are
 *    refused (G_IO_ERROR_NOT_SUPPORTED); no D-Bus bus is ever reached;
 *    the mount table is empty and never changes; no GIO module is ever
 *    loaded from a file; a descriptor has no path; every program is
 *    started by posix_spawn (close-descriptors, working directory,
 *    search path from envp, automatic reaping; a child setup function
 *    refused); GIO's defaults are the built-in ones.
 * 3. Known answers through the API WebKit uses: the main loop and its
 *    sources, timeouts, GThreadPool, GMutex, GCond and GRWLock,
 *    GVariant (serialised bytes pinned), GKeyFile, GString, GArray,
 *    GHashTable, GRegex, GObject properties and signals (the generic
 *    marshaller: libffi's ffi_call), GTask, GCancellable, GFile on
 *    TheTaaJ's file system, GSocket over a socket pair and a named
 *    AF_UNIX socket, GResolver's getaddrinfo path.
 * 4. Hostile input through the public API, from a fixed generator (the
 *    counts are pinned, the same on both machines): GVariant serialised
 *    data changed at random, and GVariant text; GKeyFile; GMarkup;
 *    GRegex catastrophic patterns stopped by PCRE2's limits; GDateTime's
 *    ISO 8601 parser; UTF-8 and UTF-16 validation and conversion;
 *    base64, whole and in steps. */
#define PORT_TEST "glib-test"
#include "port-test.h"

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <gio/gio.h>
#include <gio/gunixmounts.h>
#include <gio/gunixsocketaddress.h>
#include <glib-object.h>
#include <glib-unix.h>
#include <glib.h>
#include <glib/gstdio.h>
#include <spawn.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

/* ---- pinned results (from the first run, the same on both machines) ---- */

#define PINNED_VARIANT_NORMAL 568
/* The host's strtod gives ERANGE for a subnormal result (glibc's and
 * musl's way), and GVariant's parser then refuses a printed subnormal
 * double; TheTaaJ's decimal strtod gives ERANGE only for 0 and infinity
 * (C leaves it to the library), so those texts are parsed back there. */
#ifdef GLIB_TEST_HOST
#define PINNED_VARIANT_TEXT 5961
#else
#define PINNED_VARIANT_TEXT 6000
#endif
#define PINNED_KEYFILE_LOADED 3141
#define PINNED_MARKUP_PARSED 695
#define PINNED_DATETIME_PARSED 220
#define PINNED_UTF8_VALID 348
#define PINNED_BASE64_SUM 5107707446632019038ull

/* ---- a fixed generator ---- */

static guint64 rng_state = 0x9e3779b97f4a7c15ull;

static guint32 rng(void) {
    rng_state ^= rng_state << 13;
    rng_state ^= rng_state >> 7;
    rng_state ^= rng_state << 17;
    return (guint32)(rng_state >> 11);
}

/* Changes 1-4 bytes of DATA (LENGTH > 0) at random: a random byte, a
 * bit flipped, a byte dropped (shortening *LENGTH) or one doubled (if
 * there is room in CAPACITY). */
static void mutate(guint8 *data, gsize *length, gsize capacity) {
    int changes = 1 + (int)(rng() % 4);
    for (int c = 0; c < changes && *length > 0; c++) {
        gsize at = rng() % *length;
        switch (rng() % 4) {
        case 0:
            data[at] = (guint8)rng();
            break;
        case 1:
            data[at] ^= (guint8)(1u << (rng() % 8));
            break;
        case 2:
            memmove(data + at, data + at + 1, *length - at - 1);
            (*length)--;
            break;
        default:
            if (*length < capacity) {
                memmove(data + at + 1, data + at, *length - at);
                (*length)++;
            }
            break;
        }
    }
}

/* ---- 1. upstream's programs ---- */

struct upstream {
    const char *name;
    int passed, skipped;
    /* Test paths TheTaaJ cannot have, skipped by name. */
    const char *skip[16];
};

/* Why each skip:
 *   THREADS  more than 63 threads at once: TheTaaJ's C library has 64
 *            signal slots a process (libc/c/signal.c SLOTS), so the
 *            64th pthread_create gives EAGAIN
 *   SYSTEM   system(), which needs a shell on the test disk
 *   DEVICE   /dev/null stats as a regular file (the dev service's files
 *            are files to the C library), so it maps as an empty one
 *   FORK     fork() or g_test_trap_fork(): TheTaaJ has posix_spawn only
 *   SH       a shell at /bin/sh or in PATH: the test disk has none
 *   ICONV    a character the target charset lacks: the C library's
 *            iconv (musl's) writes '*' and counts it, as POSIX allows;
 *            g_convert still gives ILLEGAL_SEQUENCE, but upstream wants
 *            glibc's bytes_read of 0
 *   GLIBC    glibc's own strftime for the year 1 (%C "0", %E and %O
 *            kept as written); C says %C is 00-99, as TheTaaJ gives
 *   PIPE     upstream wants G_SPAWN_ERROR_INVAL from fds 0-999
 *            colliding with the fork path's internal pipe, which
 *            TheTaaJ's posix_spawn path has not; TheTaaJ reports the
 *            first closed one instead (G_SPAWN_ERROR_FAILED, EBADF;
 *            glib-test's spawning checks that)
 *   FDPATH   g_unix_fd_query_path, G_FILE_ERROR_NOSYS on TheTaaJ
 *   PASSWD   no user database: getpwuid_r(0) finds no one (GLib warns,
 *            and gives "somebody" and $HOME)
 *   PARENT   a child signals its parent: on TheTaaJ a program may signal
 *            only itself and its own children (libc/c/signal.c, kill)
 * Not run: thread-pool-slow, upstream's "slow" suite (minutes of
 * sleeps). */
static const struct upstream glib_programs[] = {
    {"array-test", 116, 4, {NULL}},
    {"asyncqueue", 7, 0, {NULL}},
    {"atomic", 2, 0, {NULL}},
    {"base64", 28, 0, {NULL}},
    {"bitlock", 2, 0, {NULL}},
    {"bookmarkfile", 96, 0, {NULL}},
    {"bytes", 21, 0, {NULL}},
    {"cache", 1, 0, {NULL}},
    {"charset", 2, 0, {NULL}},
    {"checksum", 1851, 0, {NULL}},
    {"collate", 0, 9, {NULL}},
    {"completion", 1, 0, {NULL}},
    {"cond", 3, 1, {NULL}},
    {"convert", 13, 1, {"/conversion/illegal-sequence", NULL}}, /* ICONV */
    {"dataset", 15, 0, {NULL}},
    {"date", 118, 4, {"/date/strftime", NULL}}, /* GLIBC */
    {"dir", 3, 0, {NULL}},
    {"environment", 6, 1, {NULL}},
    {"error", 10, 1, {NULL}},
    {"fileutils", 25, 2, {NULL}},
    {"guuid", 2, 0, {NULL}},
    {"gvariant", 76, 0, {NULL}},
    {"hash", 34, 0, {NULL}},
    {"hmac", 37, 0, {NULL}},
    {"hook", 2, 0, {NULL}},
    {"hostutils", 4, 0, {NULL}},
    {"io-channel-basic", 0, 1, {"/gio/io-basics", NULL}},               /* SYSTEM */
    {"io-channel", 4, 0, {NULL}},
    {"keyfile", 38, 0, {NULL}},
    {"list", 20, 0, {NULL}},
    {"logging", 21, 0, {NULL}},
    {"macros", 3, 0, {NULL}},
    {"mainloop", 48, 3, {"/mainloop/simultaneous-source-context-destruction", NULL}}, /* THREADS */
    {"mappedfile", 6, 1, {"/mappedfile/device", NULL}},                  /* DEVICE */
    {"mapping", 2, 1, {"/mapping/private-child", NULL}}, /* PARENT */
    {"markup", 1, 0, {NULL}},
    {"markup-parse", 74, 0, {NULL}},
    {"markup-collect", 22, 0, {NULL}},
    {"markup-escape", 42, 0, {NULL}},
    {"markup-subparser", 14, 0, {NULL}},
    {"max-version", 1, 0, {NULL}},
    {"memchunk", 1, 0, {NULL}},
    {"mem-overflow", 2, 0, {NULL}},
    {"monotonic-time", 5, 0, {NULL}},
    {"mutex", 15, 2, {"/thread/mutex5", "/thread/mutex/errno", NULL}}, /* THREADS */
    {"node", 6, 0, {NULL}},
    {"once", 3, 2, {"/once/multi-threaded", "/once-init/multi-threaded", NULL}}, /* THREADS */
    {"onceinit", 1, 0, {NULL}},
    {"option-context", 61, 0, {NULL}},
    {"option-argv0", 0, 1, {NULL}},
    {"overflow", 6, 0, {NULL}},
    {"pathbuf", 3, 0, {NULL}},
    {"pattern", 90, 0, {NULL}},
    {"print", 0, 1, {NULL}},
    {"private", 8, 0, {NULL}},
    {"protocol", 9, 0, {NULL}},
    {"queue", 12, 0, {NULL}},
    {"rand", 2, 0, {NULL}},
    {"rcbox", 9, 0, {NULL}},
    {"rec-mutex", 29, 0, {NULL}},
    {"refcount", 4, 0, {NULL}},
    {"refstring", 8, 0, {NULL}},
    {"regex", 878, 0, {NULL}},
    {"relation", 1, 0, {NULL}},
    {"rwlock", 7, 1, {"/thread/rwlock7", NULL}},                         /* THREADS */
    {"scannerapi", 8, 0, {NULL}},
    {"search-utils", 6, 0, {NULL}},
    {"sequence", 16, 0, {NULL}},
    {"shell", 52, 0, {NULL}},
    {"slice", 4, 0, {NULL}},
    {"slist", 14, 0, {NULL}},
    {"sort", 5, 0, {NULL}},
    {"spawn-multithreaded", 2, 2, {"/gthread/spawn-childs", "/gthread/spawn-childs-threads", NULL}}, /* SYSTEM */
    {"spawn-path-search", 7, 0, {NULL}},
    {"spawn-singlethread", 6, 3, {"/gthread/spawn-stderr-socket", "/gthread/spawn-script",
                                  "/gthread/spawn-async-with-invalid-fds", NULL}}, /* SH, SH, PIPE */
    {"spawn-test", 0, 2, {"/spawn/basics", "/spawn/stdio-overwrite", NULL}}, /* SH */
    {"strfuncs", 53, 1, {NULL}},
    {"string", 25, 0, {NULL}},
    {"strvbuilder", 7, 0, {NULL}},
    {"testing", 43, 3, {"/forking/fail assertion", "/forking/patterns", "/forking/timeout", NULL}}, /* FORK */
    {"testing-nonfatal", 0, 0, {NULL}},
    {"test-printf", 24, 0, {NULL}},
    {"thread", 7, 0, {NULL}},
    {"thread-deprecated", 6, 0, {NULL}},
    {"thread-pool", 5, 1, {NULL}},
    {"timeout", 5, 0, {NULL}},
    {"timer", 10, 0, {NULL}},
    {"tree", 7, 0, {NULL}},
    {"types", 1, 0, {NULL}},
    {"utf8-performance", 36, 0, {NULL}},
    {"utf8-pointer", 3, 0, {NULL}},
    {"utf8-private", 3, 0, {NULL}},
    {"utf8-validate", 238, 0, {NULL}},
    {"utf8-misc", 7, 0, {NULL}},
    {"utils", 37, 4, {"/utils/find-program", "/utils/find-program-for-path", "/utils/username", "/utils/realname", NULL}},
    /* SH, SH, PASSWD, PASSWD */
    {"utils-isolated", 10, 1, {NULL}},
    {"utils-unisolated", 0, 1, {"/utils/xdgdirs", NULL}}, /* PASSWD */
    {"unicode", 41, 1, {NULL}},
    {"unicode-encoding", 1, 0, {NULL}},
    {"unicode-normalize", 3, 1, {NULL}},
    {"uri", 24, 0, {NULL}},
    {"1bit-mutex", 0, 2, {"/glib/1bit-mutex/int", "/glib/1bit-mutex/pointer", NULL}}, /* THREADS */
    {"642026", 1, 0, {NULL}},
    {"autoptr", 57, 0, {NULL}},
    {"include", 1, 0, {NULL}},
    {"poll-fdset", 0, 1, {NULL}},
    {"unix", 18, 4, {"/glib-unix/closefrom", "/glib-unix/fd-query-path", "/glib-unix/get-passwd-entry/root", NULL}},
    /* FORK, FDPATH, PASSWD */
    {"gdatetime", 59, 15, {NULL}},
    {"gwakeup", 2, 0, {NULL}},
    {"overflow-fallback", 6, 0, {NULL}},
    {"refcount-macro", 4, 0, {NULL}},
    {"1bit-emufutex", 0, 2, {"/glib/1bit-mutex-emufutex/int", "/glib/1bit-mutex-emufutex/pointer", NULL}}, /* THREADS */
    {"642026-ec", 1, 0, {NULL}},
};

static const struct upstream gobject_programs[] = {
    {"notify-init", 1, 0, {NULL}},
    {"notify-init2", 1, 0, {NULL}},
    {"custom-dispatch", 2, 0, {NULL}},
    {"qdata", 2, 0, {NULL}},
    {"basics-gobject", 1, 0, {NULL}},
    {"boxed", 27, 0, {NULL}},
    {"deftype", 0, 0, {NULL}},
    {"deprecated-properties", 3, 0, {NULL}},
    {"enums", 4, 0, {NULL}},
    {"max-version", 1, 0, {NULL}},
    {"override", 1, 0, {NULL}},
    {"param", 31, 1, {NULL}},
    {"references", 4, 0, {NULL}},
    {"basic-signals", 1, 0, {NULL}},
    {"singleton", 2, 0, {NULL}},
    {"threadtests", 5, 0, {NULL}},
    {"dynamictests", 1, 1, {"/GObject/threaded-dynamic-ref-unref-init", NULL}}, /* THREADS */
    {"binding", 19, 0, {NULL}},
    {"bindinggroup", 11, 0, {NULL}},
    {"properties", 14, 0, {NULL}},
    {"properties-introspection", 2, 0, {NULL}},
    {"reference", 29, 0, {NULL}},
    {"flags", 1, 0, {NULL}},
    {"value", 9, 0, {NULL}},
    {"type", 6, 0, {NULL}},
    {"closure", 6, 0, {NULL}},
    {"closure-refcount", 1, 0, {NULL}},
    {"object", 1, 1, {NULL}},
    {"signal-handler", 7, 0, {NULL}},
    {"ifaceproperties", 7, 0, {NULL}},
    {"signalgroup", 9, 0, {NULL}},
    {"testing", 1, 0, {NULL}},
    {"type-flags", 4, 0, {NULL}},
    {"objects-refcount2", 1, 0, {NULL}},
    {"properties-refcount1", 1, 0, {NULL}},
    {"properties-refcount2", 1, 0, {NULL}},
    {"properties-refcount3", 1, 0, {NULL}},
    {"properties-refcount4", 1, 0, {NULL}},
    {"autoptr", 6, 0, {NULL}},
    {"accumulator", 1, 0, {NULL}},
    {"signals", 33, 0, {NULL}},
    {"defaultiface", 2, 0, {NULL}},
    {"dynamictype", 2, 0, {NULL}},
    {"gobject-private", 3, 0, {NULL}},
    {"objects-refcount1", 1, 0, {NULL}},
    {"signals-refcount1", 1, 0, {NULL}},
    {"signals-refcount2", 1, 0, {NULL}},
    {"signals-refcount3", 1, 0, {NULL}},
    {"signals-refcount4", 1, 0, {NULL}},
};

/* How long one upstream program may take (emulated AArch64 is about
 * ten times slower than x86-64 with KVM). */
#if defined(__aarch64__)
#define UPSTREAM_SECONDS 900
#else
#define UPSTREAM_SECONDS 180
#endif

/* Runs DIR/NAME (by its absolute path, as Meson runs it, with
 * G_TEST_SRCDIR and G_TEST_BUILDDIR naming DIR: upstream's tests find
 * their data and helpers by them) with ARGS, its standard output and
 * error in OUT; its exit code, or -1 if it did not start or exit. */
static int run_program(const char *dir, const char *name, char *const *args_in, const char *out) {
    static char home[PATH_MAX];
    if (!home[0] && !getcwd(home, sizeof home))
        return -1;
    char path[PATH_MAX + 128], dir_path[PATH_MAX + 64];
    snprintf(dir_path, sizeof dir_path, "%s/%s", strcmp(home, "/") == 0 ? "" : home, dir);
    snprintf(path, sizeof path, "%s/%s", dir_path, name);
    char *args[40];
    int n = 0;
    args[n++] = path;
    for (int i = 0; args_in[i] && n < 39; i++)
        args[n++] = args_in[i];
    args[n] = NULL;
    /* TMPDIR on the test disk, not /tmp: TaajFS keeps modes and links,
     * which upstream's file tests look at; /tmp keeps neither. */
    char src_var[PATH_MAX + 80], build_var[PATH_MAX + 80], tmp_var[PATH_MAX + 80];
    snprintf(src_var, sizeof src_var, "G_TEST_SRCDIR=%s", dir_path);
    snprintf(build_var, sizeof build_var, "G_TEST_BUILDDIR=%s", dir_path);
    snprintf(tmp_var, sizeof tmp_var, "TMPDIR=%s/upstream-tmp", strcmp(home, "/") == 0 ? "" : home);
    char *env[64];
    int e = 0;
    for (char **v = environ; *v && e < 60; v++)
        if (strncmp(*v, "G_TEST_SRCDIR=", 14) != 0 && strncmp(*v, "G_TEST_BUILDDIR=", 16) != 0 &&
            strncmp(*v, "TMPDIR=", 7) != 0)
            env[e++] = *v;
    env[e++] = src_var;
    env[e++] = build_var;
    env[e++] = tmp_var;
    env[e] = NULL;
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, out, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    posix_spawn_file_actions_adddup2(&actions, 1, 2);
    pid_t child;
    int started = posix_spawn(&child, path, &actions, NULL, args, env) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    /* A program that hangs is stopped after UPSTREAM_SECONDS. */
    int status;
    for (int waited = 0;; waited++) {
        pid_t ended = waitpid(child, &status, WNOHANG);
        if (ended == child)
            break;
        if (ended != 0 || waited >= UPSTREAM_SECONDS * 10) {
            kill(child, SIGKILL);
            waitpid(child, &status, 0);
            printf("glib-test: upstream %s/%s stopped after %d s\n", dir, name, UPSTREAM_SECONDS);
            return -1;
        }
        usleep(100000);
    }
    if (!WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

/* DIR/NAME --tap, with -s for each skipped path. */
static int run_upstream(const char *dir, const struct upstream *u, const char *out) {
    char *args[2 + 2 * G_N_ELEMENTS(u->skip)];
    int n = 0;
    args[n++] = "--tap";
    for (int s = 0; u->skip[s]; s++) {
        args[n++] = "-s";
        args[n++] = (char *)u->skip[s];
    }
    args[n] = NULL;
    return run_program(dir, u->name, args, out);
}

/* Counts OUT's TAP results: "ok" (a "# SKIP" one skipped), "not ok" (a
 * "# TODO" one skipped: upstream's expected failures). */
static void count_tap(const char *out, int *passed, int *skipped, int *failed) {
    *passed = *skipped = *failed = 0;
    FILE *f = fopen(out, "r");
    if (!f)
        return;
    char line[4096];
    while (fgets(line, sizeof line, f)) {
        if (strncmp(line, "not ok", 6) == 0) {
            if (strstr(line, "# TODO"))
                (*skipped)++;
            else
                (*failed)++;
        } else if (strncmp(line, "ok ", 3) == 0) {
            if (strstr(line, "# SKIP"))
                (*skipped)++;
            else
                (*passed)++;
        }
    }
    fclose(f);
}

static int upstream_all_passed, upstream_all_skipped;

/* The first line of OUT that tells why a test failed. */
static void first_reason(const char *out, char *reason, size_t size) {
    snprintf(reason, size, "no reason printed");
    FILE *f = fopen(out, "r");
    if (!f)
        return;
    char line[1024];
    while (fgets(line, sizeof line, f))
        if (strstr(line, "ERROR") || strstr(line, "FATAL") || strstr(line, "Did not see") ||
            strncmp(line, "not ok", 6) == 0) {
            line[strcspn(line, "\n")] = '\0';
            snprintf(reason, size, "%s", line);
            break;
        }
    fclose(f);
}

/* After a failure, which of the program's paths fail: each path it
 * lists (-l) that is not skipped, run alone (-p), and each that fails
 * printed with its reason - every failure at once, not only the first
 * (a failed assertion ends the program). */
static void diagnose(const char *dir, const struct upstream *u) {
    char list[160], one[160];
    snprintf(list, sizeof list, "out/%s-%s.list", dir, u->name);
    snprintf(one, sizeof one, "out/%s-%s.one", dir, u->name);
    char *list_args[] = {"-l", NULL};
    if (run_program(dir, u->name, list_args, list) != 0) {
        printf("glib-test: upstream %s/%s: -l failed\n", dir, u->name);
        return;
    }
    FILE *f = fopen(list, "r");
    if (!f)
        return;
    char path[512];
    int shown = 0;
    while (fgets(path, sizeof path, f)) {
        /* "# /path" (TAP, the default), or "/path". */
        path[strcspn(path, "\n")] = '\0';
        char *name = path;
        if (strncmp(name, "# /", 3) == 0)
            name += 2;
        if (name[0] != '/')
            continue;
        memmove(path, name, strlen(name) + 1);
        int skipped = 0;
        for (int s = 0; u->skip[s]; s++)
            skipped |= strcmp(u->skip[s], path) == 0;
        if (skipped)
            continue;
        char *args[] = {"--tap", "-p", path, NULL};
        int code = run_program(dir, u->name, args, one);
        int passed, skips, failed;
        count_tap(one, &passed, &skips, &failed);
        if (code != 0 || failed != 0) {
            char reason[600];
            first_reason(one, reason, sizeof reason);
            if (shown++ < 40)
                printf("  | %s: exit %d: %s\n", path, code, reason);
        }
    }
    fclose(f);
    printf("glib-test: upstream %s/%s: %d path(s) failing\n", dir, u->name, shown);
}

static void upstream_set(const char *dir, const struct upstream *programs, size_t count) {
    check(g_mkdir_with_parents("upstream-tmp", 0755) == 0);
    for (size_t i = 0; i < count; i++) {
        const struct upstream *u = &programs[i];
        char out[160];
        snprintf(out, sizeof out, "out/%s-%s.tap", dir, u->name);
        int code = run_upstream(dir, u, out);
        int passed, skipped, failed;
        count_tap(out, &passed, &skipped, &failed);
        upstream_all_passed += passed;
        upstream_all_skipped += skipped;
        printf("glib-test: upstream %s/%s: exit %d, %d passed, %d skipped, %d failed\n", dir, u->name, code, passed,
               skipped, failed);
        int right = code == 0 && failed == 0 && passed == u->passed && skipped == u->skipped;
        check(right);
        if (!right && (code != 0 || failed != 0))
            diagnose(dir, u);
        else if (!right)
            printf("glib-test: upstream %s/%s: %d passed and %d skipped were expected\n", dir, u->name, u->passed,
                   u->skipped);
    }
}

/* ---- 2. TheTaaJ's choices ---- */

static void records_refused(void) {
    GResolver *resolver = g_resolver_get_default();
    GError *error = NULL;
    const GResolverRecordType types[] = {G_RESOLVER_RECORD_SRV, G_RESOLVER_RECORD_MX, G_RESOLVER_RECORD_TXT,
                                         G_RESOLVER_RECORD_SOA, G_RESOLVER_RECORD_NS};
    int refused = 0;
    for (size_t i = 0; i < G_N_ELEMENTS(types); i++) {
        GList *records = g_resolver_lookup_records(resolver, "example.org", types[i], NULL, &error);
        refused += records == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED);
        g_clear_error(&error);
    }
    check(refused == 5);
    GList *targets = g_resolver_lookup_service(resolver, "http", "tcp", "example.org", NULL, &error);
    check(targets == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
    g_object_unref(resolver);
}

static void no_bus(void) {
    GError *error = NULL;
    const GBusType buses[] = {G_BUS_TYPE_SESSION, G_BUS_TYPE_SYSTEM, G_BUS_TYPE_STARTER};
    int refused = 0;
    /* Whatever the environment names. */
    g_setenv("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/bus", TRUE);
    g_setenv("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/tmp/bus", TRUE);
    g_setenv("DBUS_STARTER_BUS_TYPE", "session", TRUE);
    g_setenv("DISPLAY", ":0", TRUE);
    for (size_t i = 0; i < G_N_ELEMENTS(buses); i++) {
        gchar *address = g_dbus_address_get_for_bus_sync(buses[i], NULL, &error);
        refused += address == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED);
        g_free(address);
        g_clear_error(&error);
        GDBusConnection *bus = g_bus_get_sync(buses[i], NULL, &error);
        refused += bus == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED);
        g_clear_error(&error);
    }
    check(refused == 6);
    /* autolaunch: (dbus-launch) is never tried: the patch's stub answers,
     * not a failed spawn of dbus-launch. */
    GDBusConnection *c = g_dbus_connection_new_for_address_sync("autolaunch:", G_DBUS_CONNECTION_FLAGS_AUTHENTICATION_CLIENT,
                                                                NULL, NULL, &error);
    check(c == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_FAILED) &&
          strstr(error->message, "not implemented for this OS") != NULL);
    g_clear_error(&error);
    g_unsetenv("DBUS_SESSION_BUS_ADDRESS");
    g_unsetenv("DBUS_SYSTEM_BUS_ADDRESS");
    g_unsetenv("DBUS_STARTER_BUS_TYPE");
    g_unsetenv("DISPLAY");
    /* A proxy (as WebKit's time zone watch makes one) gets an error. */
    GDBusProxy *proxy = g_dbus_proxy_new_for_bus_sync(G_BUS_TYPE_SYSTEM, G_DBUS_PROXY_FLAGS_DO_NOT_AUTO_START, NULL,
                                                      "org.freedesktop.timedate1", "/org/freedesktop/timedate1",
                                                      "org.freedesktop.timedate1", NULL, &error);
    check(proxy == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
}

static gboolean stop_loop(gpointer loop) {
    g_main_loop_quit(loop);
    return G_SOURCE_REMOVE;
}

static void count_signal(gpointer counter) {
    (*(int *)counter)++;
}

static void no_mounts(void) {
    guint64 when = 1;
    GList *entries = g_unix_mount_entries_get(&when);
    check(entries == NULL && when == 0);
    when = 1;
    GList *points = g_unix_mount_points_get(&when);
    check(points == NULL && when == 0);
    check(!g_unix_mount_entries_changed_since(0) && !g_unix_mount_points_changed_since(0));
    check(g_unix_mount_entry_at("/", NULL) == NULL && g_unix_mount_entry_for("/", NULL) == NULL);
    /* The monitor: no events in a second. */
    GUnixMountMonitor *monitor = g_unix_mount_monitor_get();
    int events = 0;
    g_signal_connect_swapped(monitor, "mounts-changed", G_CALLBACK(count_signal), &events);
    g_signal_connect_swapped(monitor, "mountpoints-changed", G_CALLBACK(count_signal), &events);
    GMainLoop *loop = g_main_loop_new(NULL, FALSE);
    g_timeout_add(1000, stop_loop, loop);
    g_main_loop_run(loop);
    g_main_loop_unref(loop);
    check(events == 0);
    g_object_unref(monitor);
    GVolumeMonitor *volumes = g_volume_monitor_get();
    GList *mounts = g_volume_monitor_get_mounts(volumes);
    GList *drives = g_volume_monitor_get_connected_drives(volumes);
    check(mounts == NULL && drives == NULL);
    g_object_unref(volumes);
}

static int printed_errors;

static void count_printerr(const gchar *text) {
    (void)text;
    printed_errors++;
}

static void no_modules(void) {
    /* A directory with a module-shaped file: never read. Upstream would
     * open the file and print "Failed to load module" (the file is not
     * a module); on TheTaaJ it is never opened, so nothing is printed. */
    g_mkdir_with_parents("/tmp/gio-modules", 0755);
    check(g_file_set_contents("/tmp/gio-modules/libgiotest.so", "not a module", -1, NULL));
    printed_errors = 0;
    GPrintFunc old_printerr = g_set_printerr_handler(count_printerr);
    GList *loaded = g_io_modules_load_all_in_directory("/tmp/gio-modules");
    check(loaded == NULL);
    g_io_modules_scan_all_in_directory("/tmp/gio-modules");
    GIOModule *module = g_io_module_new("/tmp/gio-modules/libgiotest.so");
    check(!g_type_module_use(G_TYPE_MODULE(module)));
    g_set_printerr_handler(old_printerr);
    check(printed_errors == 0);
    g_object_unref(module);
    g_unlink("/tmp/gio-modules/libgiotest.so");
    g_rmdir("/tmp/gio-modules");
}

static void built_in_defaults(void) {
    GNetworkMonitor *network = g_network_monitor_get_default();
    check(network != NULL && strcmp(G_OBJECT_TYPE_NAME(network), "GNetworkMonitorBase") == 0 &&
          g_network_monitor_get_network_available(network));
    GProxyResolver *proxy = g_proxy_resolver_get_default();
    check(proxy != NULL && strcmp(G_OBJECT_TYPE_NAME(proxy), "GDummyProxyResolver") == 0);
    gchar **proxies = g_proxy_resolver_lookup(proxy, "https://example.org/", NULL, NULL);
    check(proxies != NULL && g_strv_length(proxies) == 1 && strcmp(proxies[0], "direct://") == 0);
    g_strfreev(proxies);
    GPowerProfileMonitor *power = g_power_profile_monitor_dup_default();
    /* GIO's D-Bus monitor, which finds no bus and so no power saving. */
    check(power != NULL && strcmp(G_OBJECT_TYPE_NAME(power), "GPowerProfileMonitorDBus") == 0 &&
          !g_power_profile_monitor_get_power_saver_enabled(power));
    g_object_unref(power);
    /* No file monitor backend: a file is polled (WebKit watches files
     * only: FilePathWatcher, FileMonitorGLib, the network cache's dump
     * file), and a directory is refused ("Unable to find default local
     * file monitor type"), as upstream does without one. */
    check(g_file_set_contents("/tmp/glib-test-watched", "x", 1, NULL));
    GFile *file = g_file_new_for_path("/tmp/glib-test-watched");
    GFileMonitor *watch = g_file_monitor(file, G_FILE_MONITOR_NONE, NULL, NULL);
    check(watch != NULL && strcmp(G_OBJECT_TYPE_NAME(watch), "GPollFileMonitor") == 0);
    if (watch && strcmp(G_OBJECT_TYPE_NAME(watch), "GPollFileMonitor") != 0)
        printf("glib-test: the file monitor is a %s\n", G_OBJECT_TYPE_NAME(watch));
    g_clear_object(&watch);
    g_object_unref(file);
    g_remove("/tmp/glib-test-watched");
    GError *refused = NULL;
    file = g_file_new_for_path("/tmp");
    watch = g_file_monitor_directory(file, G_FILE_MONITOR_NONE, NULL, &refused);
    check(watch == NULL && g_error_matches(refused, G_IO_ERROR, G_IO_ERROR_FAILED));
    g_clear_object(&watch);
    g_clear_error(&refused);
    g_object_unref(file);
    GError *error = NULL;
    int fd = open("/tmp", O_RDONLY);
    gchar *path = g_unix_fd_query_path(fd, &error);
    check(path == NULL && g_error_matches(error, G_FILE_ERROR, G_FILE_ERROR_NOSYS));
    g_clear_error(&error);
    close(fd);
}

static void spawning(void) {
    GError *error = NULL;
    gchar *out = NULL;
    gint status = -1;
    /* A child setup function needs fork. */
    gchar *argv[] = {"glib/test-spawn-echo", "a", NULL};
    check(!g_spawn_sync(NULL, argv, NULL, G_SPAWN_DEFAULT, (GSpawnChildSetupFunc)(void (*)(void))g_usleep, NULL, &out, NULL,
                        &status, &error) &&
          g_error_matches(error, G_SPAWN_ERROR, G_SPAWN_ERROR_FAILED));
    g_clear_error(&error);
    /* The helper prints its arguments. */
    check(g_spawn_sync(NULL, argv, NULL, G_SPAWN_DEFAULT, NULL, NULL, &out, NULL, &status, &error) &&
          g_spawn_check_wait_status(status, NULL) && out != NULL && strcmp(out, "a") == 0);
    g_clear_error(&error);
    g_free(out);
    out = NULL;
    /* The working directory: a relative program path from it. */
    gchar *in_dir[] = {"./test-spawn-echo", "b", NULL};
    check(g_spawn_sync("glib", in_dir, NULL, G_SPAWN_DEFAULT, NULL, NULL, &out, NULL, &status, &error) &&
          g_spawn_check_wait_status(status, NULL) && out != NULL && strcmp(out, "b") == 0);
    g_clear_error(&error);
    g_free(out);
    out = NULL;
    /* The search path from envp. */
    gchar *cwd = g_get_current_dir();
    gchar *glib_dir = g_build_filename(cwd, "glib", NULL);
    gchar *path_var = g_strconcat("PATH=/nowhere:", glib_dir, NULL);
    gchar *envp[] = {path_var, NULL};
    gchar *bare[] = {"test-spawn-echo", "c", NULL};
    check(g_spawn_sync(NULL, bare, envp, G_SPAWN_SEARCH_PATH_FROM_ENVP, NULL, NULL, &out, NULL, &status, &error) &&
          g_spawn_check_wait_status(status, NULL) && out != NULL && strcmp(out, "c") == 0);
    if (error)
        printf("glib-test: the search path from envp: %s\n", error->message);
    g_clear_error(&error);
    g_free(out);
    out = NULL;
    /* The working directory is not searched: a file of the same name
     * there (runnable on the host, and TheTaaJ runs any file) is passed
     * over for the one in PATH. */
    g_mkdir_with_parents("/tmp/spawn-wd", 0755);
    check(g_file_set_contents("/tmp/spawn-wd/test-spawn-echo", "not a program", -1, NULL) &&
          g_chmod("/tmp/spawn-wd/test-spawn-echo", 0755) == 0);
    gchar *bare_d[] = {"test-spawn-echo", "d", NULL};
    check(g_spawn_sync("/tmp/spawn-wd", bare_d, envp, G_SPAWN_SEARCH_PATH_FROM_ENVP, NULL, NULL, &out, NULL, &status,
                       &error) &&
          g_spawn_check_wait_status(status, NULL) && out != NULL && strcmp(out, "d") == 0);
    g_clear_error(&error);
    g_free(out);
    out = NULL;
    /* An element that is not empty but starts with a space is a
     * directory of that name, not ".". */
    gchar *spaced_var = g_strconcat("PATH= :", glib_dir, NULL);
    gchar *spaced_envp[] = {spaced_var, NULL};
    check(g_spawn_sync("/tmp/spawn-wd", bare_d, spaced_envp, G_SPAWN_SEARCH_PATH_FROM_ENVP, NULL, NULL, &out, NULL,
                       &status, &error) &&
          g_spawn_check_wait_status(status, NULL) && out != NULL && strcmp(out, "d") == 0);
    g_clear_error(&error);
    g_free(out);
    out = NULL;
    g_free(spaced_var);
    g_unlink("/tmp/spawn-wd/test-spawn-echo");
    g_rmdir("/tmp/spawn-wd");
    gchar *missing[] = {"no-such-program", NULL};
    check(!g_spawn_sync(NULL, missing, envp, G_SPAWN_SEARCH_PATH_FROM_ENVP, NULL, NULL, NULL, NULL, &status, &error) &&
          g_error_matches(error, G_SPAWN_ERROR, G_SPAWN_ERROR_NOENT));
    g_clear_error(&error);
    g_free(path_var);
    g_free(glib_dir);
    g_free(cwd);
    /* A source descriptor that is not open: an error, not a child
     * (upstream's do_posix_spawn said success, its pid never set; the
     * patch's fix). */
    gint closed_fd = 900, target_fd = 5;
    GPid no_pid = 0;
    close(closed_fd);
    check(!g_spawn_async_with_pipes_and_fds(NULL, (const gchar *const *)argv, NULL, G_SPAWN_DEFAULT, NULL, NULL, -1,
                                            -1, -1, &closed_fd, &target_fd, 1, &no_pid, NULL, NULL, NULL, &error) &&
          error != NULL && error->domain == G_SPAWN_ERROR && no_pid == 0);
    g_clear_error(&error);
    /* Reaped by GLib (no G_SPAWN_DO_NOT_REAP_CHILD): twenty children, and
     * then no child of this program is left to wait for. */
    int started = 0;
    for (int i = 0; i < 20; i++) {
        GPid pid;
        started += g_spawn_async(NULL, argv, NULL, G_SPAWN_STDOUT_TO_DEV_NULL, NULL, NULL, &pid, &error);
        g_clear_error(&error);
    }
    check(started == 20);
    /* Asked without reaping (WNOWAIT), so GLib's own watch is never
     * robbed of a status. */
    int left = 1;
    for (int tries = 0; tries < 200 && left; tries++) {
        g_usleep(50000);
        siginfo_t info;
        errno = 0;
        left = !(waitid(P_ALL, 0, &info, WEXITED | WNOHANG | WNOWAIT) == -1 && errno == ECHILD);
    }
    check(!left);
}

/* What descriptors() sees: the child's standard input and its list of
 * open descriptors (3 to 63), started through GSubprocessLauncher as WebKit's process
 * launcher starts its processes. */
static gchar *child_descriptors(GSubprocessFlags flags, int take_fd, int in_write) {
    /* "in" for a child holding the parent's standard input to read
     * (none left from an earlier child: read out). */
    char drain[16];
    while (read(0, drain, sizeof drain) > 0)
        ;
    if (write(in_write, "in", 2) != 2)
        return NULL;
    GSubprocessLauncher *launcher = g_subprocess_launcher_new(flags | G_SUBPROCESS_FLAGS_STDOUT_PIPE);
    if (take_fd >= 0)
        g_subprocess_launcher_take_fd(launcher, take_fd, 5);
    gchar *cwd = g_get_current_dir();
    gchar *self = g_build_filename(cwd, "glib-test", NULL);
    GError *error = NULL;
    GSubprocess *child = g_subprocess_launcher_spawn(launcher, &error, self, "--fds", NULL);
    gchar *list = NULL;
    if (child && !g_subprocess_communicate_utf8(child, NULL, NULL, &list, NULL, &error))
        g_clear_pointer(&list, g_free);
    if (error)
        printf("glib-test: descriptors: %s\n", error->message);
    g_clear_error(&error);
    g_clear_object(&child);
    g_object_unref(launcher);
    g_free(self);
    g_free(cwd);
    return list;
}

static void descriptors(void) {
    /* A standard input to hand on or not: a pipe on descriptor 0 for
     * the while (TheTaaJ's test program may have none). */
    int saved_in = dup(0);
    int in_pipe[2];
    /* Never waited on: a child that has it reads "in" or nothing. */
    check(pipe(in_pipe) == 0 && dup2(in_pipe[0], 0) == 0 && fcntl(0, F_SETFL, O_NONBLOCK) == 0);
    /* A descriptor without close-on-exec, and one mapped to 5. */
    int kept[2], mapped[2];
    check(pipe(kept) == 0 && pipe(mapped) == 0);
    gchar *expected_only_5 = g_strdup(",5,");
    gchar *inherited = g_strdup_printf(",%d,", kept[0]);
    /* Closed but the target (the fork path's close-descriptors, here
     * posix_spawn's file actions), and no standard input. */
    gchar *list = child_descriptors(G_SUBPROCESS_FLAGS_NONE, dup(mapped[1]), in_pipe[1]);
    check(list != NULL && strcmp(list, expected_only_5) == 0);
    if (list && strcmp(list, expected_only_5) != 0)
        printf("glib-test: descriptors: the child had %s\n", list);
    g_free(list);
    /* Left open with INHERIT_FDS (WebKit's way): the kept one too. */
    list = child_descriptors(G_SUBPROCESS_FLAGS_INHERIT_FDS, dup(mapped[1]), in_pipe[1]);
    check(list != NULL && strstr(list, inherited) != NULL && strstr(list, ",5,") != NULL && strstr(list, "0=") == NULL);
    g_free(list);
    /* Standard input handed on when asked. */
    list = child_descriptors(G_SUBPROCESS_FLAGS_STDIN_INHERIT, -1, in_pipe[1]);
    check(list != NULL && strncmp(list, ",0=in,", 6) == 0);
    g_free(list);
    g_free(inherited);
    g_free(expected_only_5);
    close(kept[0]);
    close(kept[1]);
    close(mapped[0]);
    close(mapped[1]);
    close(in_pipe[0]);
    close(in_pipe[1]);
    if (saved_in >= 0) {
        dup2(saved_in, 0);
        close(saved_in);
    } else {
        close(0);
    }
}

/* ---- 3. known answers ---- */

static int order[8], order_count;

static gboolean record_source(gpointer tag) {
    if (order_count < 8)
        order[order_count++] = GPOINTER_TO_INT(tag);
    return G_SOURCE_REMOVE;
}

static void main_loop(void) {
    GMainLoop *loop = g_main_loop_new(NULL, FALSE);
    order_count = 0;
    /* Timeouts fire by time, idles by priority once nothing is due. */
    g_timeout_add(60, record_source, GINT_TO_POINTER(3));
    g_timeout_add(20, record_source, GINT_TO_POINTER(2));
    g_idle_add_full(G_PRIORITY_DEFAULT_IDLE, record_source, GINT_TO_POINTER(1), NULL);
    g_idle_add_full(G_PRIORITY_HIGH_IDLE, record_source, GINT_TO_POINTER(0), NULL);
    g_timeout_add(150, stop_loop, loop);
    gint64 start = g_get_monotonic_time();
    g_main_loop_run(loop);
    gint64 took = g_get_monotonic_time() - start;
    check(order_count == 4 && order[0] == 0 && order[1] == 1 && order[2] == 2 && order[3] == 3);
    check(took >= 150000);
    g_main_loop_unref(loop);
}

static gpointer invoke_from_thread(gpointer loop) {
    g_usleep(20000);
    g_main_context_invoke(NULL, stop_loop, loop);
    return NULL;
}

static void cross_thread_wake(void) {
    GMainLoop *loop = g_main_loop_new(NULL, FALSE);
    GThread *t = g_thread_new("waker", invoke_from_thread, loop);
    g_timeout_add(10000, stop_loop, loop); /* not reached unless the wake is lost */
    gint64 start = g_get_monotonic_time();
    g_main_loop_run(loop);
    check(g_get_monotonic_time() - start < 5000000);
    g_thread_join(t);
    g_main_loop_unref(loop);
}

static gint pool_sum;

static void pool_work(gpointer data, gpointer user) {
    (void)user;
    g_atomic_int_add(&pool_sum, GPOINTER_TO_INT(data));
}

static GMutex shared_lock;
static GCond shared_cond;
static int shared_counter, shared_ready;
static GRWLock rw_lock;
static int rw_value;

static gpointer lock_worker(gpointer unused) {
    (void)unused;
    for (int i = 0; i < 10000; i++) {
        g_mutex_lock(&shared_lock);
        shared_counter++;
        g_mutex_unlock(&shared_lock);
    }
    g_mutex_lock(&shared_lock);
    shared_ready++;
    g_cond_signal(&shared_cond);
    g_mutex_unlock(&shared_lock);
    for (int i = 0; i < 2000; i++) {
        g_rw_lock_writer_lock(&rw_lock);
        int v = rw_value;
        rw_value = v + 1;
        g_rw_lock_writer_unlock(&rw_lock);
        g_rw_lock_reader_lock(&rw_lock);
        (void)rw_value;
        g_rw_lock_reader_unlock(&rw_lock);
    }
    return NULL;
}

static void threads(void) {
    GError *error = NULL;
    GThreadPool *pool = g_thread_pool_new(pool_work, NULL, 4, FALSE, &error);
    check(pool != NULL && error == NULL);
    pool_sum = 0;
    for (int i = 1; i <= 1000; i++)
        g_thread_pool_push(pool, GINT_TO_POINTER(i), NULL);
    g_thread_pool_free(pool, FALSE, TRUE);
    check(pool_sum == 500500);
    GThread *workers[8];
    shared_counter = shared_ready = rw_value = 0;
    for (int i = 0; i < 8; i++)
        workers[i] = g_thread_new("locker", lock_worker, NULL);
    g_mutex_lock(&shared_lock);
    gint64 until = g_get_monotonic_time() + 30 * G_TIME_SPAN_SECOND;
    while (shared_ready < 8)
        if (!g_cond_wait_until(&shared_cond, &shared_lock, until))
            break;
    g_mutex_unlock(&shared_lock);
    for (int i = 0; i < 8; i++)
        g_thread_join(workers[i]);
    check(shared_ready == 8 && shared_counter == 80000 && rw_value == 16000);
    /* g_cond_wait_until times out. */
    g_mutex_lock(&shared_lock);
    gint64 before = g_get_monotonic_time();
    gboolean signalled = g_cond_wait_until(&shared_cond, &shared_lock, before + 50000);
    g_mutex_unlock(&shared_lock);
    check(!signalled && g_get_monotonic_time() - before >= 50000);
}

static void variants(void) {
    GVariant *v = g_variant_ref_sink(g_variant_new_parsed(
        "(%s, %u, [1, 2, 3], {'a': <true>, 'b': <@ay [0x01, 0xff]>}, @mi nothing, 3.5)", "hello", (guint32)42));
    check(g_variant_is_normal_form(v));
    gsize size = g_variant_get_size(v);
    const guint8 *bytes = g_variant_get_data(v);
    /* The serialised form (little endian, as both machines are). */
    static const guint8 expected[] = {
        0x68, 0x65, 0x6c, 0x6c, 0x6f, 0x00, 0x00, 0x00, 0x2a, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02,
        0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x61, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
        0x62, 0x02, 0x00, 0x00, 0x00, 0x00, 0x62, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xff, 0x00,
        0x61, 0x79, 0x02, 0x0c, 0x1e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x40, 0x38, 0x38, 0x18, 0x06};
    int same = size == sizeof expected && memcmp(bytes, expected, size) == 0;
    if (!same) {
        printf("glib-test: GVariant bytes (%zu):", size);
        for (gsize i = 0; i < size; i++)
            printf(" 0x%02x,", bytes[i]);
        printf("\n");
    }
    check(same);
    gchar *text = g_variant_print(v, TRUE);
    GVariant *back = g_variant_parse(NULL, text, NULL, NULL, NULL);
    check(back != NULL && g_variant_equal(back, v));
    g_variant_unref(back);
    g_free(text);
    GVariant *copy = g_variant_new_from_data(g_variant_get_type(v), bytes, size, FALSE, NULL, NULL);
    check(g_variant_equal(copy, v));
    g_variant_unref(copy);
    g_variant_unref(v);
}

static void key_files(void) {
    GKeyFile *k = g_key_file_new();
    const char *data = "# comment\n[Group One]\nname=value\nlist=a;b;c\nnumber=-17\nflag=true\nname[fr]=valeur\n"
                       "[Two]\nescaped=line\\none\\ttab\n";
    GError *error = NULL;
    check(g_key_file_load_from_data(k, data, -1, G_KEY_FILE_KEEP_TRANSLATIONS, &error));
    gchar *value = g_key_file_get_string(k, "Group One", "name", NULL);
    gsize n = 0;
    gchar **list = g_key_file_get_string_list(k, "Group One", "list", &n, NULL);
    check(value && strcmp(value, "value") == 0 && n == 3 && strcmp(list[2], "c") == 0 &&
          g_key_file_get_integer(k, "Group One", "number", NULL) == -17 &&
          g_key_file_get_boolean(k, "Group One", "flag", NULL));
    gchar *escaped = g_key_file_get_string(k, "Two", "escaped", NULL);
    check(escaped && strcmp(escaped, "line\none\ttab") == 0);
    gchar *missing = g_key_file_get_string(k, "Two", "nothing", &error);
    check(missing == NULL && g_error_matches(error, G_KEY_FILE_ERROR, G_KEY_FILE_ERROR_KEY_NOT_FOUND));
    g_clear_error(&error);
    g_free(value);
    g_free(escaped);
    g_strfreev(list);
    g_key_file_free(k);
}

static void containers(void) {
    GString *s = g_string_new(NULL);
    for (int i = 0; i < 1000; i++)
        g_string_append_printf(s, "%d,", i);
    check(s->len == 3890 && g_str_has_suffix(s->str, "999,"));
    g_string_replace(s, ",", "", 0);
    check(s->len == 2890);
    g_string_free(s, TRUE);
    GArray *a = g_array_new(FALSE, TRUE, sizeof(gint));
    for (gint i = 0; i < 10000; i++)
        g_array_append_val(a, i);
    g_array_remove_range(a, 100, 9800);
    check(a->len == 200 && g_array_index(a, gint, 100) == 9900);
    g_array_unref(a);
    GHashTable *h = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    for (int i = 0; i < 5000; i++)
        g_hash_table_insert(h, g_strdup_printf("key%d", i), GINT_TO_POINTER(i));
    for (int i = 0; i < 5000; i += 2) {
        gchar *key = g_strdup_printf("key%d", i);
        g_hash_table_remove(h, key);
        g_free(key);
    }
    check(g_hash_table_size(h) == 2500 && GPOINTER_TO_INT(g_hash_table_lookup(h, "key4999")) == 4999 &&
          !g_hash_table_contains(h, "key4998"));
    g_hash_table_unref(h);
}

static void regexes(void) {
    GError *error = NULL;
    GRegex *r = g_regex_new("(?<word>\\p{L}+)-(\\d+)", G_REGEX_OPTIMIZE, 0, &error);
    check(r != NULL && error == NULL);
    GMatchInfo *m = NULL;
    check(g_regex_match(r, "xx Überall-42 yy", 0, &m));
    gchar *word = g_match_info_fetch_named(m, "word");
    gchar *number = g_match_info_fetch(m, 2);
    check(word && strcmp(word, "Überall") == 0 && number && strcmp(number, "42") == 0);
    g_free(word);
    g_free(number);
    g_match_info_free(m);
    gchar *replaced = g_regex_replace(r, "a-1 b-2", -1, 0, "\\2:\\g<word>", 0, NULL);
    check(replaced && strcmp(replaced, "1:a 2:b") == 0);
    g_free(replaced);
    g_regex_unref(r);
    /* A pattern that does not compile. */
    check(g_regex_new("(unclosed", 0, 0, &error) == NULL && error != NULL && error->domain == G_REGEX_ERROR);
    g_clear_error(&error);
}

/* A GObject with a property and a signal taking a string and an int:
 * the signal goes through the generic marshaller (ffi_call). */
typedef struct {
    GObject parent;
    gint level;
} TestThing;
typedef struct {
    GObjectClass parent_class;
} TestThingClass;
static GType test_thing_get_type(void);
G_DEFINE_TYPE(TestThing, test_thing, G_TYPE_OBJECT)
enum { PROP_0, PROP_LEVEL };
static guint thing_signal;

static void test_thing_set_property(GObject *object, guint id, const GValue *value, GParamSpec *spec) {
    if (id == PROP_LEVEL)
        ((TestThing *)object)->level = g_value_get_int(value);
    else
        G_OBJECT_WARN_INVALID_PROPERTY_ID(object, id, spec);
}

static void test_thing_get_property(GObject *object, guint id, GValue *value, GParamSpec *spec) {
    if (id == PROP_LEVEL)
        g_value_set_int(value, ((TestThing *)object)->level);
    else
        G_OBJECT_WARN_INVALID_PROPERTY_ID(object, id, spec);
}

static void test_thing_class_init(TestThingClass *klass) {
    GObjectClass *object_class = G_OBJECT_CLASS(klass);
    object_class->set_property = test_thing_set_property;
    object_class->get_property = test_thing_get_property;
    g_object_class_install_property(object_class, PROP_LEVEL,
                                    g_param_spec_int("level", NULL, NULL, -10, 10, 0, G_PARAM_READWRITE | G_PARAM_EXPLICIT_NOTIFY));
    thing_signal = g_signal_new("said", G_TYPE_FROM_CLASS(klass), G_SIGNAL_RUN_LAST, 0, g_signal_accumulator_first_wins,
                                NULL, NULL, G_TYPE_INT, 2, G_TYPE_STRING, G_TYPE_INT);
}

static void test_thing_init(TestThing *self) {
    self->level = 0;
}

static gint said_handler(TestThing *thing, const gchar *text, gint number, gpointer data) {
    (void)thing;
    *(int *)data += 1;
    return (gint)strlen(text) * 100 + number;
}

static void notified(gpointer counter) {
    (*(int *)counter)++;
}

static void objects(void) {
    TestThing *t = g_object_new(test_thing_get_type(), "level", 3, NULL);
    int notifies = 0, calls = 0;
    g_signal_connect_swapped(t, "notify::level", G_CALLBACK(notified), &notifies);
    g_object_set(t, "level", 7, NULL);
    gint level = 0;
    g_object_get(t, "level", &level, NULL);
    check(level == 7 && notifies == 0); /* explicit notify: none without g_object_notify */
    g_object_notify(G_OBJECT(t), "level");
    check(notifies == 1);
    g_signal_connect(t, "said", G_CALLBACK(said_handler), &calls);
    gint result = 0;
    g_signal_emit(t, thing_signal, 0, "four", 5, &result);
    check(calls == 1 && result == 405);
    g_object_unref(t);
}

static void task_done(GObject *source, GAsyncResult *result, gpointer holder) {
    (void)source;
    GError *error = NULL;
    gssize value = g_task_propagate_int(G_TASK(result), &error);
    int *out = g_object_get_data(G_OBJECT(holder), "out");
    *out = error == NULL ? (int)value : -1;
    g_main_loop_quit(g_object_get_data(G_OBJECT(holder), "loop"));
    g_clear_error(&error);
}

static void task_thread(GTask *task, gpointer source, gpointer data, GCancellable *cancellable) {
    (void)source;
    (void)cancellable;
    g_task_return_int(task, GPOINTER_TO_INT(data) * 2);
}

static gpointer cancel_later(gpointer cancellable) {
    g_usleep(30000);
    g_cancellable_cancel(cancellable);
    return NULL;
}

static void cancel_wait(GTask *task, gpointer source, gpointer data, GCancellable *cancellable) {
    (void)source;
    (void)data;
    gint64 until = g_get_monotonic_time() + 10 * G_TIME_SPAN_SECOND;
    while (!g_cancellable_is_cancelled(cancellable) && g_get_monotonic_time() < until)
        g_usleep(1000);
    if (!g_task_return_error_if_cancelled(task))
        g_task_return_int(task, 0);
}

static void tasks(void) {
    GMainLoop *loop = g_main_loop_new(NULL, FALSE);
    GObject *holder = g_object_new(G_TYPE_OBJECT, NULL);
    int out = 0;
    g_object_set_data(holder, "out", &out);
    g_object_set_data(holder, "loop", loop);
    GTask *task = g_task_new(NULL, NULL, task_done, holder);
    g_task_set_task_data(task, GINT_TO_POINTER(21), NULL);
    g_task_run_in_thread(task, task_thread);
    g_object_unref(task);
    g_main_loop_run(loop);
    check(out == 42);
    /* A cancellable cancelled from another thread. */
    GCancellable *cancellable = g_cancellable_new();
    GTask *waiting = g_task_new(NULL, cancellable, NULL, NULL);
    GThread *canceller = g_thread_new("canceller", cancel_later, cancellable);
    g_task_run_in_thread_sync(waiting, cancel_wait);
    GError *error = NULL;
    check(g_task_propagate_int(waiting, &error) == -1 && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED));
    g_clear_error(&error);
    g_thread_join(canceller);
    g_object_unref(waiting);
    g_object_unref(cancellable);
    g_object_unref(holder);
    g_main_loop_unref(loop);
}

static void files(void) {
    GError *error = NULL;
    GFile *dir = g_file_new_for_path("/tmp/gfile-test");
    g_file_make_directory(dir, NULL, NULL);
    GFile *file = g_file_get_child(dir, "a.txt");
    check(g_file_replace_contents(file, "some text\n", 10, NULL, FALSE, G_FILE_CREATE_NONE, NULL, NULL, &error));
    g_clear_error(&error);
    gchar *contents = NULL;
    gsize length = 0;
    check(g_file_load_contents(file, NULL, &contents, &length, NULL, NULL) && length == 10 &&
          memcmp(contents, "some text\n", 10) == 0);
    g_free(contents);
    GFileInfo *info = g_file_query_info(file, "standard::*", G_FILE_QUERY_INFO_NONE, NULL, &error);
    check(info && g_file_info_get_size(info) == 10 && g_file_info_get_file_type(info) == G_FILE_TYPE_REGULAR);
    g_clear_object(&info);
    g_clear_error(&error);
    /* The file system's own information: no mount table, so whatever
     * statvfs says, and nothing made up - the disk's size and room, and
     * for /tmp, whose files are in memory and whose size the C library
     * cannot say (ENOSYS), an error. */
    GFile *here = g_file_new_for_path(".");
    GFileInfo *fs = g_file_query_filesystem_info(here, "filesystem::*", NULL, &error);
    check(fs != NULL && g_file_info_has_attribute(fs, G_FILE_ATTRIBUTE_FILESYSTEM_SIZE) &&
          g_file_info_has_attribute(fs, G_FILE_ATTRIBUTE_FILESYSTEM_FREE) &&
          g_file_info_get_attribute_uint64(fs, G_FILE_ATTRIBUTE_FILESYSTEM_SIZE) > 0);
    if (error)
        printf("glib-test: filesystem info: %s\n", error->message);
    g_clear_error(&error);
    if (fs)
        printf("glib-test: filesystem info: type %s, readonly %s\n",
               g_file_info_has_attribute(fs, G_FILE_ATTRIBUTE_FILESYSTEM_TYPE)
                   ? g_file_info_get_attribute_string(fs, G_FILE_ATTRIBUTE_FILESYSTEM_TYPE)
                   : "none",
               g_file_info_has_attribute(fs, G_FILE_ATTRIBUTE_FILESYSTEM_READONLY) ? "given" : "none");
    g_clear_object(&fs);
    g_object_unref(here);
#ifndef GLIB_TEST_HOST
    fs = g_file_query_filesystem_info(dir, "filesystem::*", NULL, &error);
    check(fs == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_object(&fs);
    g_clear_error(&error);
#endif
    GFile *moved = g_file_get_child(dir, "b.txt");
    check(g_file_move(file, moved, G_FILE_COPY_NONE, NULL, NULL, NULL, NULL) && !g_file_query_exists(file, NULL) &&
          g_file_query_exists(moved, NULL));
    GFileEnumerator *e = g_file_enumerate_children(dir, "standard::name", G_FILE_QUERY_INFO_NONE, NULL, NULL);
    int entries = 0, right_name = 0;
    GFileInfo *child;
    while (e && (child = g_file_enumerator_next_file(e, NULL, NULL))) {
        entries++;
        right_name += strcmp(g_file_info_get_name(child), "b.txt") == 0;
        g_object_unref(child);
    }
    g_clear_object(&e);
    check(entries == 1 && right_name == 1);
    check(g_file_delete(moved, NULL, NULL) && g_file_delete(dir, NULL, NULL) && !g_file_query_exists(dir, NULL));
    g_object_unref(moved);
    g_object_unref(file);
    g_object_unref(dir);
}

static void sockets(void) {
    GError *error = NULL;
    int pair[2];
    check(socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0);
    GSocket *a = g_socket_new_from_fd(pair[0], &error);
    GSocket *b = g_socket_new_from_fd(pair[1], &error);
    check(a != NULL && b != NULL);
    if (a && b) {
        check(g_socket_send(a, "ping", 4, NULL, NULL) == 4);
        char buffer[16] = {0};
        check(g_socket_condition_timed_wait(b, G_IO_IN, G_USEC_PER_SEC * 5, NULL, NULL) &&
              g_socket_receive(b, buffer, sizeof buffer, NULL, NULL) == 4 && memcmp(buffer, "ping", 4) == 0);
    }
    g_clear_object(&a);
    g_clear_object(&b);
    /* A named AF_UNIX socket: a listener and a client through GIO. */
    g_unlink("/tmp/glib-test.sock");
    GSocketListener *listener = g_socket_listener_new();
    GSocketAddress *address = g_unix_socket_address_new("/tmp/glib-test.sock");
    check(g_socket_listener_add_address(listener, address, G_SOCKET_TYPE_STREAM, G_SOCKET_PROTOCOL_DEFAULT, NULL, NULL, &error));
    g_clear_error(&error);
    GSocketClient *client = g_socket_client_new();
    GSocketConnection *out = g_socket_client_connect(client, G_SOCKET_CONNECTABLE(address), NULL, &error);
    g_clear_error(&error);
    GSocketConnection *in = out ? g_socket_listener_accept(listener, NULL, NULL, &error) : NULL;
    g_clear_error(&error);
    check(out != NULL && in != NULL);
    if (out && in) {
        GOutputStream *o = g_io_stream_get_output_stream(G_IO_STREAM(out));
        GInputStream *i = g_io_stream_get_input_stream(G_IO_STREAM(in));
        gsize moved = 0;
        char buffer[16] = {0};
        check(g_output_stream_write_all(o, "hello", 5, &moved, NULL, NULL) && moved == 5 &&
              g_input_stream_read_all(i, buffer, 5, &moved, NULL, NULL) && moved == 5 && memcmp(buffer, "hello", 5) == 0);
    }
    g_clear_object(&in);
    g_clear_object(&out);
    g_object_unref(client);
    g_object_unref(address);
    g_socket_listener_close(listener);
    g_object_unref(listener);
    g_unlink("/tmp/glib-test.sock");
}

static void resolving(void) {
    GResolver *resolver = g_resolver_get_default();
    GError *error = NULL;
    /* An address written as one is not looked up; localhost is
     * GResolver's own. */
    GList *found = g_resolver_lookup_by_name(resolver, "127.0.0.1", NULL, &error);
    check(found != NULL && g_list_length(found) == 1);
    g_resolver_free_addresses(found);
    found = g_resolver_lookup_by_name(resolver, "localhost", NULL, &error);
    check(found != NULL);
    g_resolver_free_addresses(found);
    /* A name: getaddrinfo on a worker thread. With no network at all the
     * answer is an error of the resolver's own; with one, addresses. */
    found = g_resolver_lookup_by_name(resolver, "example.invalid", NULL, &error);
    check(found == NULL && error != NULL && error->domain == G_RESOLVER_ERROR);
    printf("glib-test: example.invalid: %s\n", error ? error->message : "found");
    g_clear_error(&error);
    g_resolver_free_addresses(found);
    g_object_unref(resolver);
}

/* ---- 4. hostile input ---- */

static void variant_fuzz(void) {
    const char *samples[] = {
        "(%s, [1, 2, 3], {'k': <'v'>}, @mi 5, (true, 2.5, @ay [1, 2]))",
        "[{'a', <(1, 'x')>}, {'b', <@a(sv) [('y', <3>)]>}]",
        "@a(yqiuxtdsog) [(1, 2, 3, 4, 5, 6, 7.0, 'eight', '/nine', 'sig')]",
        "<<<[@mmb just just true, just nothing, nothing]>>>",
    };
    int normal = 0, texts = 0;
    for (size_t s = 0; s < G_N_ELEMENTS(samples); s++) {
        GVariant *v = g_variant_ref_sink(s == 0 ? g_variant_new_parsed(samples[s], "str") : g_variant_new_parsed(samples[s]));
        gsize size = g_variant_get_size(v);
        guint8 *data = g_malloc(size + 64);
        for (int round = 0; round < 1500; round++) {
            memcpy(data, g_variant_get_data(v), size);
            gsize length = size;
            mutate(data, &length, size + 64);
            guint8 *copy = g_memdup2(data, length);
            GVariant *hostile =
                g_variant_ref_sink(g_variant_new_from_data(g_variant_get_type(v), copy, length, FALSE, g_free, copy));
            GVariant *fixed = g_variant_get_normal_form(hostile);
            normal += g_variant_is_normal_form(hostile);
            gchar *text = g_variant_print(fixed, TRUE);
            GVariant *back = g_variant_parse(NULL, text, NULL, NULL, NULL);
            if (back) {
                texts++;
                g_variant_unref(back);
            }
            /* The text changed, parsed again - when it is still UTF-8:
             * the parser does not check (a string literal that is not
             * gives g_variant_new_string's critical and a NULL value;
             * design section 9's integration list). */
            gsize tlen = strlen(text);
            gchar *bent = g_malloc(tlen + 17);
            memcpy(bent, text, tlen);
            mutate((guint8 *)bent, &tlen, tlen + 16);
            bent[tlen] = '\0';
            GVariant *maybe = g_utf8_validate(bent, -1, NULL) ? g_variant_parse(NULL, bent, NULL, NULL, NULL) : NULL;
            if (maybe)
                g_variant_unref(maybe);
            g_free(bent);
            g_free(text);
            g_variant_unref(fixed);
            g_variant_unref(hostile);
        }
        g_free(data);
        g_variant_unref(v);
    }
    printf("glib-test: GVariant hostile: %d of 6000 in normal form, %d printed and parsed back\n", normal, texts);
    check(normal == PINNED_VARIANT_NORMAL);
    check(texts == PINNED_VARIANT_TEXT);
}

static void markup_start(GMarkupParseContext *c, const gchar *name, const gchar **names, const gchar **values,
                         gpointer data, GError **error) {
    (void)c;
    (void)name;
    (void)names;
    (void)values;
    (void)data;
    (void)error;
}

static void keyfile_markup_fuzz(void) {
    const char *keyfile = "[Desktop Entry]\nName=Thing\nName[de]=Ding\nExec=thing %U\nList=a;b\\;c;d;\nNum=0x10\n"
                          "[Other]\nKey=value with \\s spaces \\n and \\\\ backslash\n# comment\n";
    const char *markup = "<?xml version=\"1.0\"?><root a=\"1\" b='&amp;&lt;'><child>text &#x41;&#66;</child>"
                         "<![CDATA[raw <stuff>]]><!-- c --><empty/></root>";
    GMarkupParser parser = {markup_start, NULL, NULL, NULL, NULL};
    int loaded = 0, parsed = 0;
    guint8 buffer[512];
    for (int round = 0; round < 4000; round++) {
        gsize length = strlen(keyfile);
        memcpy(buffer, keyfile, length);
        mutate(buffer, &length, sizeof buffer);
        GKeyFile *k = g_key_file_new();
        if (g_key_file_load_from_data(k, (const gchar *)buffer, length, G_KEY_FILE_KEEP_TRANSLATIONS, NULL)) {
            loaded++;
            gchar *all = g_key_file_to_data(k, NULL, NULL);
            g_free(all);
            gchar **groups = g_key_file_get_groups(k, NULL);
            for (int g = 0; groups[g]; g++) {
                gchar **keys = g_key_file_get_keys(k, groups[g], NULL, NULL);
                for (int i = 0; keys && keys[i]; i++) {
                    gchar *s = g_key_file_get_string(k, groups[g], keys[i], NULL);
                    gsize n = 0;
                    gchar **l = g_key_file_get_string_list(k, groups[g], keys[i], &n, NULL);
                    g_free(s);
                    g_strfreev(l);
                    (void)g_key_file_get_integer(k, groups[g], keys[i], NULL);
                }
                g_strfreev(keys);
            }
            g_strfreev(groups);
        }
        g_key_file_free(k);
        length = strlen(markup);
        memcpy(buffer, markup, length);
        mutate(buffer, &length, sizeof buffer);
        GMarkupParseContext *c = g_markup_parse_context_new(&parser, G_MARKUP_TREAT_CDATA_AS_TEXT, NULL, NULL);
        /* In pieces, as a stream comes. */
        gboolean ok = TRUE;
        for (gsize at = 0; ok && at < length; at += 7)
            ok = g_markup_parse_context_parse(c, (const gchar *)buffer + at, MIN(7, length - at), NULL);
        if (ok && g_markup_parse_context_end_parse(c, NULL))
            parsed++;
        g_markup_parse_context_free(c);
    }
    printf("glib-test: GKeyFile hostile: %d of 4000 loaded; GMarkup hostile: %d of 4000 parsed\n", loaded, parsed);
    check(loaded == PINNED_KEYFILE_LOADED);
    check(parsed == PINNED_MARKUP_PARSED);
}

static void regex_limits(void) {
    /* Catastrophic backtracking: PCRE2's match limit stops it with an
     * error, quickly, not a hang. */
    GError *error = NULL;
    GRegex *r = g_regex_new("^(a+)+$", 0, 0, &error);
    gchar *subject = g_strnfill(40, 'a');
    subject[39] = 'b';
    gint64 start = g_get_monotonic_time();
    gboolean matched = g_regex_match_full(r, subject, -1, 0, 0, NULL, &error);
    check(!matched && g_error_matches(error, G_REGEX_ERROR, G_REGEX_ERROR_MATCH));
    check(g_get_monotonic_time() - start < 60 * G_USEC_PER_SEC);
    g_clear_error(&error);
    g_regex_unref(r);
    /* Nested groups past PCRE2's parentheses limit (250): refused. */
    GString *deep = g_string_new(NULL);
    for (int i = 0; i < 300; i++)
        g_string_append_c(deep, '(');
    g_string_append_c(deep, 'x');
    for (int i = 0; i < 300; i++)
        g_string_append_c(deep, ')');
    check(g_regex_new(deep->str, 0, 0, &error) == NULL && error != NULL);
    g_clear_error(&error);
    g_string_free(deep, TRUE);
    /* Invalid UTF-8 in a subject: no match, no crash. */
    r = g_regex_new("\\w+", 0, 0, NULL);
    check(!g_regex_match(r, "\xff\xfe abc", 0, NULL));
    g_regex_unref(r);
    g_free(subject);
}

static void datetime_fuzz(void) {
    const char *good[] = {"2016-08-24T22:10:42Z", "2016-08-24T22:10:42.123456+05:30", "20160824T221042-0800",
                          "2016-W34-3T22:10:42Z", "2016-237T22:10:42Z", "1970-01-01T00:00:00Z"};
    GTimeZone *utc = g_time_zone_new_utc();
    int right = 1;
    for (size_t i = 0; i < G_N_ELEMENTS(good); i++) {
        GDateTime *d = g_date_time_new_from_iso8601(good[i], utc);
        right &= d != NULL;
        if (d)
            g_date_time_unref(d);
    }
    GDateTime *d = g_date_time_new_from_iso8601("2016-08-24T22:10:42.5+05:30", utc);
    right &= d && g_date_time_to_unix(d) == 1472056842 && g_date_time_get_microsecond(d) == 500000;
    if (d)
        g_date_time_unref(d);
    check(right);
    const char *bad[] = {"", "2016-13-01T00:00:00Z", "2016-02-30T00:00:00Z", "2016-08-24T25:00:00Z", "2016-08-24",
                         "99999-01-01T00:00:00Z", "2016-08-24T22:10:42+25:00", "2016-08-24T22:10:42.Z"};
    int refused = 0;
    for (size_t i = 0; i < G_N_ELEMENTS(bad); i++) {
        GDateTime *b = g_date_time_new_from_iso8601(bad[i], utc);
        refused += b == NULL;
        if (b)
            g_date_time_unref(b);
    }
    check(refused == (int)G_N_ELEMENTS(bad));
    int parsed = 0;
    char buffer[64];
    for (int round = 0; round < 6000; round++) {
        const char *base = good[rng() % G_N_ELEMENTS(good)];
        gsize length = strlen(base);
        memcpy(buffer, base, length);
        mutate((guint8 *)buffer, &length, sizeof buffer - 1);
        buffer[length] = '\0';
        GDateTime *x = g_date_time_new_from_iso8601(buffer, utc);
        if (x) {
            parsed++;
            gchar *text = g_date_time_format_iso8601(x);
            g_free(text);
            g_date_time_unref(x);
        }
    }
    g_time_zone_unref(utc);
    printf("glib-test: GDateTime hostile: %d of 6000 parsed\n", parsed);
    check(parsed == PINNED_DATETIME_PARSED);
}

static void unicode(void) {
    /* Known invalid forms: overlong, surrogates, past U+10FFFF, cut. */
    const char *invalid[] = {"\xc0\xaf", "\xe0\x80\xaf", "\xed\xa0\x80", "\xf4\x90\x80\x80", "\xf8\x88\x80\x80\x80",
                             "\xe2\x82", "\x80", "a\xffz"};
    int refused = 0;
    for (size_t i = 0; i < G_N_ELEMENTS(invalid); i++)
        refused += !g_utf8_validate(invalid[i], -1, NULL);
    check(refused == (int)G_N_ELEMENTS(invalid));
    check(g_utf8_validate("\xf4\x8f\xbf\xbf \xef\xbb\xbf \xc3\xa9", -1, NULL));
    /* UTF-16: a lone surrogate is refused both ways. */
    gunichar2 lone[] = {0x0041, 0xd800, 0x0042, 0};
    GError *error = NULL;
    gchar *out = g_utf16_to_utf8(lone, -1, NULL, NULL, &error);
    check(out == NULL && g_error_matches(error, G_CONVERT_ERROR, G_CONVERT_ERROR_ILLEGAL_SEQUENCE));
    g_clear_error(&error);
    gunichar2 pair[] = {0xd83d, 0xde00, 0};
    out = g_utf16_to_utf8(pair, -1, NULL, NULL, NULL);
    check(out && strcmp(out, "\xf0\x9f\x98\x80") == 0);
    glong written = 0;
    gunichar2 *back = g_utf8_to_utf16(out, -1, NULL, &written, NULL);
    check(back && written == 2 && back[0] == 0xd83d && back[1] == 0xde00);
    g_free(back);
    g_free(out);
    /* Random bytes: validation agrees with a conversion's success. */
    int valid = 0, agree = 1;
    guint8 bytes[24];
    for (int round = 0; round < 20000; round++) {
        gsize length = 1 + rng() % 23;
        for (gsize i = 0; i < length; i++) {
            guint32 r = rng();
            /* Mostly ASCII and UTF-8 lead and trail bytes. */
            bytes[i] = (guint8)(r % 3 == 0 ? (0x80 | (r >> 8) % 64) : r % 3 == 1 ? (0xc2 + (r >> 8) % 51) : (r >> 8));
        }
        gboolean is_valid = g_utf8_validate_len((const gchar *)bytes, length, NULL);
        valid += is_valid;
        gunichar2 *u16 = g_utf8_to_utf16((const gchar *)bytes, (glong)length, NULL, NULL, NULL);
        gboolean nul = memchr(bytes, 0, length) != NULL;
        if (!nul)
            agree &= (u16 != NULL) == is_valid;
        g_free(u16);
        gchar *normal = g_utf8_normalize((const gchar *)bytes, (gssize)length, G_NORMALIZE_ALL);
        g_free(normal);
    }
    printf("glib-test: UTF-8 hostile: %d of 20000 valid\n", valid);
    check(agree);
    check(valid == PINNED_UTF8_VALID);
    /* g_convert through the C library's iconv: Latin-1 both ways. */
    gsize r = 0, w = 0;
    gchar *latin = g_convert("\xc3\xa9t\xc3\xa9", -1, "ISO-8859-1", "UTF-8", &r, &w, NULL);
    check(latin && w == 3 && (guint8)latin[0] == 0xe9);
    gchar *utf8 = latin ? g_convert(latin, 3, "UTF-8", "ISO-8859-1", NULL, &w, NULL) : NULL;
    check(utf8 && strcmp(utf8, "\xc3\xa9t\xc3\xa9") == 0);
    g_free(latin);
    g_free(utf8);
}

static void base64(void) {
    const struct {
        const char *plain, *encoded;
    } known[] = {{"", ""}, {"f", "Zg=="}, {"fo", "Zm8="}, {"foo", "Zm9v"}, {"foob", "Zm9vYg=="}, {"fooba", "Zm9vYmE="},
                 {"foobar", "Zm9vYmFy"}};
    int right = 1;
    for (size_t i = 0; i < G_N_ELEMENTS(known); i++) {
        gchar *e = g_base64_encode((const guchar *)known[i].plain, strlen(known[i].plain));
        gsize n = 0;
        guchar *d = g_base64_decode(known[i].encoded, &n);
        right &= strcmp(e, known[i].encoded) == 0 && n == strlen(known[i].plain) && memcmp(d, known[i].plain, n) == 0;
        g_free(e);
        g_free(d);
    }
    check(right);
    /* Hostile: junk is skipped, '=' in the middle, odd lengths; decoding
     * in steps of every size gives what decoding whole gives. */
    guint64 sum = 0;
    int steps_agree = 1;
    char text[80];
    for (int round = 0; round < 5000; round++) {
        gsize length = rng() % 79;
        for (gsize i = 0; i < length; i++) {
            static const char alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=\n\r !-_*";
            text[i] = alphabet[rng() % (sizeof alphabet - 1)];
        }
        text[length] = '\0';
        gsize n = 0;
        guchar *whole = g_base64_decode(text, &n);
        for (gsize i = 0; i < n; i++)
            sum = sum * 31 + whole[i];
        sum += n;
        gsize chunk = 1 + rng() % 9;
        guchar out[80];
        gsize got = 0;
        gint state = 0;
        guint save = 0;
        for (gsize at = 0; at < length; at += chunk)
            got += g_base64_decode_step(text + at, MIN(chunk, length - at), out + got, &state, &save);
        steps_agree &= got == n && memcmp(out, whole, n) == 0;
        g_free(whole);
    }
    printf("glib-test: base64 hostile: sum %" G_GUINT64_FORMAT "\n", sum);
    check(steps_agree);
    check(sum == PINNED_BASE64_SUM);
}

int main(int argc, char **argv) {
    /* The child mode descriptors() starts: what standard input holds,
     * as ",0=in," (the parent's pipe, with "in" in it; closed, it gives
     * EBADF, and on TheTaaJ a program handed no standard input reads
     * the end at once), then which of descriptors 3 to 63 are open.
     * Standard output and error are left out: the caller's pipe and the
     * console. */
    if (argc == 2 && strcmp(argv[1], "--fds") == 0) {
        printf(",");
        char in[8];
        ssize_t got = read(0, in, sizeof in);
        if (got > 0)
            printf("0=%.*s,", (int)got, in);
        for (int fd = 3; fd < 64; fd++)
            if (fcntl(fd, F_GETFD) != -1)
                printf("%d,", fd);
        return 0;
    }
    port_start();
    mkdir("out", 0755);
    g_setenv("TMPDIR", "/tmp", TRUE);
    records_refused();
    no_bus();
#ifndef GLIB_TEST_HOST
    /* (On the host - the same release, ports/glib/glib.patch and
     * __TAAJ__, built with ASan and UBSan - Linux's mount table and
     * GIO's Linux defaults are kept, and upstream's programs are run by
     * Meson: these are TheTaaJ's alone.) */
    no_mounts();
    built_in_defaults();
#endif
    no_modules();
    spawning();
    descriptors();
    main_loop();
    cross_thread_wake();
    threads();
    variants();
    key_files();
    containers();
    regexes();
    objects();
    tasks();
    files();
    sockets();
    resolving();
    variant_fuzz();
    keyfile_markup_fuzz();
    regex_limits();
    datetime_fuzz();
    unicode();
    base64();
#ifndef GLIB_TEST_HOST
    upstream_set("glib", glib_programs, G_N_ELEMENTS(glib_programs));
    upstream_set("gobject", gobject_programs, G_N_ELEMENTS(gobject_programs));
    printf("glib-test: upstream: %d passed, %d skipped in all\n", upstream_all_passed, upstream_all_skipped);
#endif
    return port_done();
}
