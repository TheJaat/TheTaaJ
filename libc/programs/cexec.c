/* cexec - exec that keeps the pid (J57), checked from both sides.
 *
 *   cexec          sets things up, tries an exec that fails, then execs
 *                  itself as `cexec after ...`
 *   cexec after PID READ WRITE CHECKS FAILED
 *                  the new program: checks what the exec left it, and
 *                  says how many checks (both halves') passed
 *
 * Before the exec: a pipe, its read end marked close-on-exec; SIGUSR1
 * blocked, and raised, so pending; SIGUSR2 ignored. A failed exec (no
 * such program) must leave all of that as it was. After it: the same
 * pid, the close-on-exec end closed (by the kernel, at the swap), the
 * other end open, SIGUSR2 still ignored, SIGUSR1 still blocked and
 * still pending (POSIX) - and, once handled and unblocked, delivered
 * exactly once.
 *
 * The boot test (EXPECT_C) waits for "cexec: N checks, all passed". */

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

/* libc's (lib.rs): the program's own file, as /proc/self/exe names it -
 * where the shell found it (/bin/cexec now); null for a program built
 * into the kernel image. cexec's namespace has no /proc to ask. */
const char *__taaj_executable(void);

static int checks, failed;
static volatile sig_atomic_t usr1;

static void on_usr1(int signal)
{
    (void)signal;
    usr1++;
}

static int pending(int signal)
{
    sigset_t now;
    return sigpending(&now) == 0 && sigismember(&now, signal) == 1;
}

static void check(int ok, const char *what)
{
    checks++;
    if (!ok) {
        failed++;
        printf("cexec: FAILED: %s\n", what);
    }
}

static int blocked(int signal)
{
    sigset_t now;
    sigprocmask(SIG_SETMASK, NULL, &now);
    return sigismember(&now, signal) == 1;
}

static int ignored(int signal)
{
    struct sigaction action;
    return sigaction(signal, NULL, &action) == 0 && action.sa_handler == SIG_IGN;
}

static int after(char **argv)
{
    int pid = atoi(argv[2]), read_end = atoi(argv[3]), write_end = atoi(argv[4]);
    checks = atoi(argv[5]);
    failed = atoi(argv[6]);
    check(getpid() == pid, "after the exec: the same pid");
    errno = 0;
    check(fcntl(read_end, F_GETFD) == -1 && errno == EBADF, "after the exec: the close-on-exec end is closed");
    check(fcntl(write_end, F_GETFD) == 0, "after the exec: the other end is open, not close-on-exec");
    check(blocked(SIGUSR1), "after the exec: SIGUSR1 still blocked");
    check(ignored(SIGUSR2), "after the exec: SIGUSR2 still ignored");
    check(raise(SIGUSR2) == 0, "after the exec: an ignored signal is ignored");
    check(pending(SIGUSR1), "after the exec: SIGUSR1 still pending");
    check(usr1 == 0 && signal(SIGUSR1, on_usr1) != SIG_ERR, "a handler for SIGUSR1");
    sigset_t mask;
    sigemptyset(&mask);
    sigaddset(&mask, SIGUSR1);
    check(sigprocmask(SIG_UNBLOCK, &mask, NULL) == 0, "SIGUSR1 unblocked");
    check(usr1 == 1, "after the exec: the pending SIGUSR1 delivered once");
    check(!pending(SIGUSR1), "after the exec: nothing left pending");
    if (failed == 0)
        printf("cexec: %d checks, all passed\n", checks);
    else
        printf("cexec: %d of %d checks failed\n", failed, checks);
    return failed != 0;
}

int main(int argc, char **argv)
{
    if (argc == 7 && strcmp(argv[1], "after") == 0)
        return after(argv);

    int pid = getpid();
    int ends[2];
    check(pipe(ends) == 0, "a pipe");
    check(fcntl(ends[0], F_SETFD, FD_CLOEXEC) == 0, "its read end marked close-on-exec");
    sigset_t mask;
    sigemptyset(&mask);
    sigaddset(&mask, SIGUSR1);
    check(sigprocmask(SIG_BLOCK, &mask, NULL) == 0, "SIGUSR1 blocked");
    check(signal(SIGUSR2, SIG_IGN) != SIG_ERR, "SIGUSR2 ignored");
    check(raise(SIGUSR1) == 0 && pending(SIGUSR1), "SIGUSR1 raised while blocked: pending");

    /* A failed exec: -1, and everything as it was. */
    char *none[] = {"no-such-program", NULL};
    errno = 0;
    check(execv("/no-such-program", none) == -1 && errno == ENOENT, "a failed exec: -1, ENOENT");
    check(fcntl(ends[0], F_GETFD) == FD_CLOEXEC, "a failed exec: the close-on-exec end still open");
    check(fcntl(ends[1], F_GETFD) == 0, "a failed exec: the other end still open");
    check(blocked(SIGUSR1), "a failed exec: SIGUSR1 still blocked");
    check(pending(SIGUSR1), "a failed exec: SIGUSR1 still pending");
    check(ignored(SIGUSR2), "a failed exec: SIGUSR2 still ignored");
    check(getpid() == pid, "a failed exec: the same pid");

    char words[5][16];
    snprintf(words[0], sizeof words[0], "%d", pid);
    snprintf(words[1], sizeof words[1], "%d", ends[0]);
    snprintf(words[2], sizeof words[2], "%d", ends[1]);
    snprintf(words[3], sizeof words[3], "%d", checks);
    snprintf(words[4], sizeof words[4], "%d", failed);
    char *again[] = {"cexec", "after", words[0], words[1], words[2], words[3], words[4], NULL};
    fflush(stdout); /* what is buffered would go with this program */
    /* Its own file, wherever it was started from: the C programs are
     * in /bin, and "/cexec" was not found. */
    const char *self = __taaj_executable();
    if (!self)
        self = "/cexec";
    execv(self, again);
    printf("cexec: the exec of itself (%s) failed: %s\n", self, strerror(errno));
    return 1;
}
