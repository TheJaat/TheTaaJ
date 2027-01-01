/* jsc-test.c - JavaScriptCore's shell on TheTaaJ (ports/jsc, webkit-1,
 * phase 3: docs/design/jsc.md section 7), run in a boot by
 * tools/port-boot-test.sh with `with programs`, beside jsc, ICU's data
 * (icudt79l.dat) and the test files tools/build-jsc.sh puts in
 * testdata/:
 *
 *   - our own scripts (the tests directory): the language, Date and Intl on ICU's
 *     data, RegExp (Yarr, interpreted), typed arrays in the Gigacage,
 *     promises and async functions; then the collector stopping many
 *     threads (tests/gc-stress.js, six agents and the main thread with
 *     continuous collection, three times);
 *   - a slice of JSC's stress tests and of test262 (manifest.txt, made
 *     on the host by ports/jsc/select-tests.py): each must pass, or fail
 *     where the host's jsc fails it too;
 *   - the thread budget: every jsc started here reports the most
 *     threads it had at once (TAAJ_JSC_THREADS=1), which must be at most
 *     32, well under libc's 63 (docs/design/jsc.md section 5);
 *   - LLInt's speed: ports/jsc/bench.js over SunSpider 1.0.2, the V8
 *     benchmarks (v6) and, on x86_64, LongSpider, printed for comparison
 *     with the host's jsc (no check: the numbers are the result).
 *
 * Each jsc is started by posix_spawn with only TAAJ_ICU_DATA, TZ=UTC and
 * TAAJ_JSC_THREADS=1 in its environment, its output in a file, and
 * killed past its time limit. */
#define PORT_TEST "jsc-test"
#include "../../tools/port-test.h"

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define OUTPUT "run.out"
#define THREADS_MAX 32
#define MAX_ARGS 16

static int peak_threads;
static int runs_without_report;

static double now(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}

/* The file `path`, whole, as a string (NULL if it cannot be read). */
static char *slurp(const char *path) {
    int fd = open(path, O_RDONLY);
    if (fd < 0)
        return NULL;
    struct stat st;
    if (fstat(fd, &st) != 0 || st.st_size < 0) {
        close(fd);
        return NULL;
    }
    char *text = malloc((size_t)st.st_size + 1);
    size_t got = 0;
    while (text && got < (size_t)st.st_size) {
        ssize_t n = read(fd, text + got, (size_t)st.st_size - got);
        if (n <= 0)
            break;
        got += (size_t)n;
    }
    close(fd);
    if (text)
        text[got] = 0;
    return text;
}

/* The threads the jsc just ended reported at its exit, into the budget's
 * check (a jsc that exited without a report is counted too). */
static void count_threads(int status) {
    char *text = slurp(OUTPUT);
    const char *report = text ? strstr(text, "jsc-threads-peak ") : NULL;
    if (report) {
        int threads = atoi(report + strlen("jsc-threads-peak "));
        if (threads > peak_threads)
            peak_threads = threads;
    } else if (WIFEXITED(status)) {
        runs_without_report++;
    }
    free(text);
}

/* Runs `program` (jsc or suspend-test) with `args` (NULL-ended), its
 * output in OUTPUT, for at most `seconds`: its exit code, 128 + the
 * signal that ended it, or -1 for a run killed at its limit or not
 * started. */
static int run_program(const char *program, char *const args[], int seconds, double *elapsed) {
    char *argv[MAX_ARGS + 2];
    int count = 0;
    argv[count++] = (char *)program;
    for (; args[count - 1] && count <= MAX_ARGS; count++)
        argv[count] = args[count - 1];
    argv[count] = NULL;
    char *envp[] = {"TAAJ_ICU_DATA=icudt79l.dat", "TZ=UTC", "TAAJ_JSC_THREADS=1", NULL};
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, OUTPUT, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    posix_spawn_file_actions_adddup2(&actions, 1, 2);
    pid_t pid;
    double start = now();
    int spawned = posix_spawn(&pid, program, &actions, NULL, argv, envp);
    posix_spawn_file_actions_destroy(&actions);
    if (spawned != 0) {
        printf("jsc-test: cannot start %s: %s\n", program, strerror(spawned));
        return -1;
    }
    int status = 0;
    for (;;) {
        pid_t done = waitpid(pid, &status, WNOHANG);
        if (done == pid)
            break;
        if (now() - start > seconds) {
            kill(pid, SIGKILL);
            waitpid(pid, &status, 0);
            if (elapsed)
                *elapsed = now() - start;
            return -1;
        }
        struct timespec pause = {0, 5 * 1000 * 1000};
        nanosleep(&pause, NULL);
    }
    if (elapsed)
        *elapsed = now() - start;
    if (strcmp(program, "jsc") == 0)
        count_threads(status);
    if (WIFEXITED(status))
        return WEXITSTATUS(status);
    if (WIFSIGNALED(status))
        return 128 + WTERMSIG(status);
    return -1;
}

/* jsc, its threads counted. */
static int run_jsc(char *const args[], int seconds, double *elapsed) {
    return run_program("jsc", args, seconds, elapsed);
}

/* Whether OUTPUT holds `line` as a line of its own. */
static int output_has_line(const char *line) {
    char *text = slurp(OUTPUT);
    int found = 0;
    size_t length = strlen(line);
    for (const char *at = text; at && (at = strstr(at, line)); at += length) {
        if ((at == text || at[-1] == '\n') && (at[length] == '\n' || at[length] == 0)) {
            found = 1;
            break;
        }
    }
    free(text);
    return found;
}

static void show_output(void) {
    char *text = slurp(OUTPUT);
    if (text) {
        size_t length = strlen(text);
        printf("%s%s", length > 2000 ? text + length - 2000 : text, length && text[length - 1] != '\n' ? "\n" : "");
    }
    free(text);
}

/* One of our scripts: exit 0 and its "NAME: PASS" line. */
static int own(const char *name, char *option) {
    char script[64], pass[64];
    snprintf(script, sizeof script, "tests/%s.js", name);
    snprintf(pass, sizeof pass, "%s: PASS", name);
    char *args[] = {option ? option : script, option ? script : NULL, NULL};
    double seconds = 0;
    int code = run_jsc(args, 600, &seconds);
    int ok = code == 0 && output_has_line(pass);
    printf("jsc-test: %s: %s (%.1f s)\n", name, ok ? "passed" : "FAILED", seconds);
    if (!ok) {
        printf("jsc-test: %s: exit %d\n", name, code);
        show_output();
    }
    return ok;
}

/* The manifest's tests: KIND EXPECT SECONDS FILE LABEL [ARGUMENT...]. */
static void manifest(void) {
    char *text = slurp("manifest.txt");
    check(text != NULL);
    if (!text)
        return;
    int passed[2] = {0, 0}, failed_as_expected[2] = {0, 0}, unexpected[2] = {0, 0};
    for (char *line = strtok(text, "\n"); line; line = strtok(NULL, "\n")) {
        char *fields[MAX_ARGS + 6];
        int n = 0;
        for (char *field = line; field && n < MAX_ARGS + 5; n++) {
            fields[n] = field;
            char *tab = strchr(field, '\t');
            if (tab)
                *tab++ = 0;
            field = tab;
        }
        if (n < 5)
            continue;
        int kind = strcmp(fields[0], "stress") == 0 ? 0 : 1;
        int expect_pass = strcmp(fields[1], "pass") == 0;
        int seconds = atoi(fields[2]);
        char *args[MAX_ARGS + 1];
        int count = 0;
        for (int i = 5; i < n && count < MAX_ARGS - 1; i++)
            args[count++] = fields[i];
        args[count++] = fields[3];
        args[count] = NULL;
        int code = run_jsc(args, seconds, NULL);
        const char *base = strrchr(fields[3], '/');
        int async = base && base[1] == 'a';
        int ok = code == 0 && (!async || output_has_line("Test262:AsyncTestComplete"));
        if (ok && expect_pass)
            passed[kind]++;
        else if (!ok && !expect_pass)
            failed_as_expected[kind]++;
        else {
            unexpected[kind]++;
            printf("jsc-test: %s (%s): %s, expected to %s (exit %d)\n", fields[4], fields[3], ok ? "passed" : "failed",
                   expect_pass ? "pass" : "fail", code);
            if (!ok)
                show_output();
        }
        check(ok == expect_pass);
    }
    free(text);
    const char *names[2] = {"stress", "test262"};
    for (int kind = 0; kind < 2; kind++)
        printf("jsc-test: %s: %d passed, %d failed as expected, %d not as expected\n", names[kind], passed[kind],
               failed_as_expected[kind], unexpected[kind]);
}

/* The benchmarks of one suite: every .js file its LIST names. */
static void bench(const char *suite) {
    char path[128];
    snprintf(path, sizeof path, "bench/%s/LIST", suite);
    char *list = slurp(path);
    if (!list) {
        printf("jsc-test: no %s\n", path);
        check(list != NULL);
        return;
    }
    static char files[64][96];
    int n = 0;
    for (char *name = strtok(list, "\n"); name && n < 64; name = strtok(NULL, "\n")) {
        if (!*name)
            continue;
        snprintf(files[n], sizeof files[n], "bench/%s/%s%s", suite, name, strstr(name, ".js") ? "" : ".js");
        n++;
    }
    free(list);
    /* A file at a time: each run's lines are printed as it ends. */
    printf("jsc-test: bench %s (%d files)\n", suite, n);
    for (int i = 0; i < n; i++) {
        char *one[] = {"bench/bench.js", "--", files[i], NULL};
        int code = run_jsc(one, 600, NULL);
        check(code == 0);
        char *text = slurp(OUTPUT);
        for (char *line = text ? strtok(text, "\n") : NULL; line; line = strtok(NULL, "\n"))
            if (strncmp(line, "bench ", 6) == 0 && strncmp(line, "bench total", 11) != 0)
                printf("jsc-test: %s\n", line);
        free(text);
    }
}

int main(int argc, char **argv) {
    port_start();
    int only_bench = argc > 1 && strcmp(argv[1], "bench") == 0;
    if (!only_bench) {
        check(own("language", NULL));
        check(own("intl", NULL));
        check(own("regexp", NULL));
        check(own("typedarrays", NULL));
        check(own("promises", NULL));
        for (int round = 0; round < 3; round++)
            check(own("gc-stress", "--collectContinuously=true"));
        /* The collector's thread suspension on WTF alone. */
        char *none[] = {NULL};
        double seconds = 0;
        int code = run_program("suspend-test", none, 300, &seconds);
        int ok = code == 0 && output_has_line("port-test-end suspend-test");
        printf("jsc-test: suspend-test: %s (%.1f s)\n", ok ? "passed" : "FAILED", seconds);
        show_output();
        check(ok);
        manifest();
    }
    bench("sunspider-1.0.2");
    bench("v8-v6");
    /* LongSpider takes about a minute natively: emulated (AArch64, whose
     * times are reported, never compared) it would take hours. */
#if !defined(__aarch64__)
    bench("LongSpider");
#endif
    printf("jsc-test: threads: at most %d in any jsc (budget %d); %d runs without a report\n", peak_threads, THREADS_MAX,
           runs_without_report);
    check(peak_threads > 1 && peak_threads <= THREADS_MAX);
    check(runs_without_report == 0);
    return port_done();
}
