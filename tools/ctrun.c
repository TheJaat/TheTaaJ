/* ctrun.c - libc-test's runner for TheTaaJ (J89): runs each test the
 * list names, one at a time, and says how each ended.
 *
 *   with programs ctrun /ct/list [SECONDS]
 *
 * The list has a test's file name a line (tools/conformance.py writes
 * it); each is /ct/NAME. A test's own output goes where ctrun's goes, so
 * its complaints are in the log just before its result line:
 *
 *   ct: NAME pass            exited 0
 *   ct: NAME fail CODE       exited CODE
 *   ct: NAME crash SIGNAL    ended by a signal
 *   ct: NAME timeout         still running after SECONDS (default 20):
 *                            killed
 *   ct: NAME nostart ERRNO   could not be started
 *   ct: done N               the last line
 *
 * libc-test's own runner (src/common/runtest.c) forks, which TheTaaJ
 * does not do; this is the same job with posix_spawn, waitpid(WNOHANG)
 * and kill. */

#include <errno.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>

extern char **environ;

static double now(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

static void run(const char *name, double limit)
{
    char path[256];
    snprintf(path, sizeof path, "/ct/%s", name);
    char *argv[] = {path, NULL};
    pid_t pid;
    int error = posix_spawn(&pid, path, NULL, NULL, argv, environ);
    if (error != 0) {
        printf("ct: %s nostart %d\n", name, error);
        return;
    }
    double start = now();
    struct timespec tick = {0, 10 * 1000 * 1000};
    int status = 0;
    for (;;) {
        pid_t done = waitpid(pid, &status, WNOHANG);
        if (done == pid)
            break;
        if (done < 0) {
            printf("ct: %s fail waitpid-%d\n", name, errno);
            return;
        }
        if (now() - start > limit) {
            kill(pid, SIGKILL);
            waitpid(pid, &status, 0);
            printf("ct: %s timeout\n", name);
            return;
        }
        nanosleep(&tick, NULL);
    }
    if (WIFEXITED(status) && WEXITSTATUS(status) == 0)
        printf("ct: %s pass\n", name);
    else if (WIFEXITED(status))
        printf("ct: %s fail %d\n", name, WEXITSTATUS(status));
    else if (WIFSIGNALED(status))
        printf("ct: %s crash %d\n", name, WTERMSIG(status));
    else
        printf("ct: %s fail status-%d\n", name, status);
}

int main(int argc, char **argv)
{
    if (argc < 2) {
        fprintf(stderr, "usage: ctrun LIST [SECONDS]\n");
        return 2;
    }
    double limit = argc > 2 ? atof(argv[2]) : 20.0;
    /* The whole list first, and the file closed: a test is started with
     * this program's descriptors, and one that does something to them
     * must not cut the list short (it did: 44 of 58). */
    FILE *list = fopen(argv[1], "r");
    if (list == NULL) {
        fprintf(stderr, "ctrun: %s: %s\n", argv[1], strerror(errno));
        return 1;
    }
    static char names[1024][128];
    int total = 0;
    while (total < 1024 && fgets(names[total], sizeof names[total], list) != NULL) {
        names[total][strcspn(names[total], "\r\n")] = 0;
        if (names[total][0] != 0)
            total++;
    }
    fclose(list);
    printf("ct: %d tests\n", total);
    int count = 0;
    for (int i = 0; i < total; i++) {
        fflush(stdout);
        run(names[i], limit);
        fflush(stdout);
        count++;
    }
    printf("ct: done %d\n", count);
    return 0;
}
