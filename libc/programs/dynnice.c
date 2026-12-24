/* dynnice - a program linked with libc.so starts one linked with libc.so
 * at nice 7 and under a memory limit, and the child says what it got
 * (k212-images-2, K212).
 *
 * Linked with libc.so (LIBC_SO_PROGRAMS): imaged links it ahead of time
 * and composes its image, so the image's maker is imaged. The kernel
 * gives a program its image's maker's priority and memory limit
 * (`spawn_from`), so libc makes imaged's image the spawner's own before
 * it hands it on (k212-shared-images-1's bug 1). Without that, the child
 * here would run at imaged's priority and under imaged's limit.
 *
 *   dynnice        sets nice 7 and a 64 MiB memory limit, starts
 *                  /dynnice child, waits; "dynnice: started a child
 *                  at nice 7 under 64 MiB", exit 0, or what failed,
 *                  exit 1
 *   dynnice child  "dynnice: child at nice N under M MiB", exit 0 */
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

#define LIMIT (64ULL << 20)

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "child") == 0) {
        struct rlimit limit;
        if (getrlimit(RLIMIT_AS, &limit) != 0) {
            printf("dynnice: FAILED: getrlimit\n");
            return 1;
        }
        printf("dynnice: child at nice %d under %llu MiB\n", getpriority(PRIO_PROCESS, 0),
               (unsigned long long)(limit.rlim_cur >> 20));
        return 0;
    }
    if (argc != 1) {
        fprintf(stderr, "usage: dynnice\n");
        return 2;
    }
    struct rlimit limit = {LIMIT, LIMIT};
    if (setpriority(PRIO_PROCESS, 0, 7) != 0 || setrlimit(RLIMIT_AS, &limit) != 0) {
        printf("dynnice: FAILED: cannot set nice 7 and 64 MiB\n");
        return 1;
    }
    char *child[] = {"dynnice", "child", NULL};
    pid_t pid;
    int status = 0;
    if (posix_spawn(&pid, "/dynnice", NULL, NULL, child, environ) != 0 || waitpid(pid, &status, 0) != pid ||
        !WIFEXITED(status) || WEXITSTATUS(status) != 0) {
        printf("dynnice: FAILED: the child did not run\n");
        return 1;
    }
    printf("dynnice: started a child at nice 7 under 64 MiB\n");
    return 0;
}
