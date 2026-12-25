/* ctty.c - termios on TheTaaJ (J85), for the boot tests: the terminal's
 * size, its mode as a program finds it, three keys read raw - Ctrl+C
 * among them, a key and not a signal there - and the mode put back.
 *
 *   ctty: a terminal: in 1 out 1 err 1
 *   ctty: size ROWS COLUMNS
 *   ctty: found: canonical echo signals
 *   ctty: raw - type 3 keys
 *   ctty: keys 61 03 09
 *   ctty: back: canonical echo signals
 *
 * `ctty cc` (K45, k45-tty-1): termios's special characters and VMIN and
 * VTIME, each step said first, so that a test (or a person) types its
 * keys only once the terminal is in its mode:
 *
 *   ctty: vtime: 0 bytes, timed out          VMIN 0 VTIME 5, nothing typed
 *   ctty: vmin 3 - type 3 keys               then x y z
 *   ctty: vmin: 3 bytes 78 79 7a             one read
 *   ctty: intr ^X - type ctrl-c              Ctrl+C a key, not a signal
 *   ctty: intr: key 03 - now ctrl-x
 *   ctty: intr: SIGINT from ^X
 *   ctty: quit ^X - type ctrl-x
 *   ctty: quit: SIGQUIT from ^X
 *   ctty: susp off - type ctrl-z             VSUSP _POSIX_VDISABLE
 *   ctty: susp off: key 1a
 *   ctty: erase and kill (# and @) - type two lines
 *                                            a b # c Enter, x @ y Enter
 *   ctty: erase and kill: ac | y
 *   ctty: eof ^E - type a ctrl-d b ctrl-e, then ctrl-e
 *   ctty: eof ^E: ab, then the end
 *   ctty: cc: all passed
 *
 * `ctty group` (k45-tty-1): posix_spawn's POSIX_SPAWN_SETPGROUP - a
 * child that leads a group, a sibling started into it, killpg reaching
 * both, waitpid by the group; joining any other group refused (EPERM).
 * Started with programs (`with programs ctty group`):
 *
 *   ctty: group: N checks, all passed
 *
 * Both build on Linux too (cc -o ctty ctty.c), where the same checks
 * hold (k45-tty-1's journal: run there in a pseudo-terminal). */

#include <errno.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

static void say_mode(const char *what, const struct termios *t)
{
    printf("ctty: %s:%s%s%s\n", what,
           (t->c_lflag & ICANON) ? " canonical" : " raw",
           (t->c_lflag & ECHO) ? " echo" : "",
           (t->c_lflag & ISIG) ? " signals" : "");
}

static volatile sig_atomic_t got_int, got_quit;
static void on_int(int signal) { (void)signal; got_int = 1; }
static void on_quit(int signal) { (void)signal; got_quit = 1; }

static long ms_since(const struct timespec *start)
{
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (now.tv_sec - start->tv_sec) * 1000 + (now.tv_nsec - start->tv_nsec) / 1000000;
}

/* Up to five seconds for `flag`, a handler's. */
static int waited_for(volatile sig_atomic_t *flag)
{
    struct timespec tick = {0, 10000000};
    for (int i = 0; i < 500 && !*flag; i++)
        nanosleep(&tick, NULL);
    return *flag;
}

static void prompt(const char *text)
{
    printf("ctty: %s\n", text);
    fflush(stdout);
}

static int cc_failed;

static void judge(int ok, const char *good, const char *what)
{
    if (ok) {
        printf("ctty: %s\n", good);
    } else {
        printf("ctty: FAILED: %s\n", what);
        cc_failed++;
    }
    fflush(stdout);
}

static int cc_checks(void)
{
    struct termios before, t, got;
    unsigned char buffer[16];
    char said[64];
    if (tcgetattr(0, &before) != 0) {
        printf("ctty: tcgetattr: %s\n", strerror(errno));
        return 1;
    }
    struct sigaction action;
    memset(&action, 0, sizeof action);
    sigemptyset(&action.sa_mask);
    action.sa_handler = on_int;
    sigaction(SIGINT, &action, NULL);
    action.sa_handler = on_quit;
    sigaction(SIGQUIT, &action, NULL);

    /* VMIN 0, VTIME 5: half a second, then 0. */
    t = before;
    t.c_lflag &= ~(tcflag_t)(ICANON | ECHO);
    t.c_cc[VMIN] = 0;
    t.c_cc[VTIME] = 5;
    tcsetattr(0, TCSANOW, &t);
    judge(tcgetattr(0, &got) == 0 && got.c_cc[VMIN] == 0 && got.c_cc[VTIME] == 5 && !(got.c_lflag & ICANON),
          "tcgetattr: VMIN 0 VTIME 5 given back", "tcgetattr did not give back VMIN and VTIME");
    struct timespec start;
    clock_gettime(CLOCK_MONOTONIC, &start);
    ssize_t n = read(0, buffer, sizeof buffer);
    long took = ms_since(&start);
    snprintf(said, sizeof said, "VMIN 0 VTIME 5 read %zd bytes after %ld ms", n, took);
    judge(n == 0 && took >= 400 && took < 3000, "vtime: 0 bytes, timed out", said);

    /* VMIN 3, VTIME 0: one read waits for three keys. */
    t.c_cc[VMIN] = 3;
    t.c_cc[VTIME] = 0;
    tcsetattr(0, TCSANOW, &t);
    prompt("vmin 3 - type 3 keys");
    n = read(0, buffer, sizeof buffer);
    snprintf(said, sizeof said, "vmin: %zd bytes %02x %02x %02x", n, buffer[0], n > 1 ? buffer[1] : 0, n > 2 ? buffer[2] : 0);
    judge(n == 3, said, said);

    /* VINTR ^X under ISIG: Ctrl+C is a key, ^X sends SIGINT. */
    t.c_lflag |= ISIG;
    t.c_cc[VMIN] = 1;
    t.c_cc[VINTR] = 0x18;
    tcsetattr(0, TCSANOW, &t);
    prompt("intr ^X - type ctrl-c");
    n = read(0, buffer, 1);
    judge(n == 1 && buffer[0] == 0x03, "intr: key 03 - now ctrl-x", "Ctrl+C with VINTR ^X was not read as a key");
    judge(waited_for(&got_int), "intr: SIGINT from ^X", "^X as VINTR sent no SIGINT");

    /* VQUIT ^X: SIGQUIT. */
    t.c_cc[VINTR] = 0x03;
    t.c_cc[VQUIT] = 0x18;
    tcsetattr(0, TCSANOW, &t);
    got_int = 0;
    prompt("quit ^X - type ctrl-x");
    judge(waited_for(&got_quit) && !got_int, "quit: SIGQUIT from ^X", "^X as VQUIT sent no SIGQUIT");

    /* VSUSP off: Ctrl+Z is a key. */
    t.c_cc[VQUIT] = 0x1c;
    t.c_cc[VSUSP] = _POSIX_VDISABLE;
    tcsetattr(0, TCSANOW, &t);
    prompt("susp off - type ctrl-z");
    n = read(0, buffer, 1);
    judge(n == 1 && buffer[0] == 0x1a, "susp off: key 1a", "Ctrl+Z with VSUSP off was not read as a key");

    /* Canonical, VERASE '#' and VKILL '@'. */
    t = before;
    t.c_cc[VERASE] = '#';
    t.c_cc[VKILL] = '@';
    tcsetattr(0, TCSANOW, &t);
    prompt("erase and kill (# and @) - type two lines");
    char first[16] = "", second[16] = "";
    n = read(0, first, sizeof first - 1);
    if (n > 0)
        first[n] = '\0';
    n = read(0, second, sizeof second - 1);
    if (n > 0)
        second[n] = '\0';
    judge(strcmp(first, "ac\n") == 0 && strcmp(second, "y\n") == 0, "erase and kill: ac | y", "VERASE '#' and VKILL '@' did not edit the lines");

    /* VEOF ^E: Ctrl+D no end of anything; ^E sends the half line, then
     * on an empty line ends the input. (Ctrl+D is then a control key in
     * the line, which TheTaaJ's terminal drops, as every control key in
     * the canonical mode - "ab"; Linux's keeps it - "a\x04b". Either way
     * it ended nothing.) */
    t = before;
    t.c_cc[VEOF] = 0x05;
    tcsetattr(0, TCSANOW, &t);
    prompt("eof ^E - type a ctrl-d b ctrl-e, then ctrl-e");
    n = read(0, first, sizeof first - 1);
    ssize_t end = read(0, second, sizeof second - 1);
    int half = (n == 2 && memcmp(first, "ab", 2) == 0) || (n == 3 && memcmp(first, "a\x04" "b", 3) == 0);
    judge(half && end == 0, "eof ^E: ab, then the end", "VEOF ^E did not end the half line and the input");

    tcsetattr(0, TCSANOW, &before);
    judge(tcgetattr(0, &got) == 0 && got.c_cc[VEOF] == 0x04 && got.c_cc[VINTR] == 0x03, "cc: put back", "tcgetattr: not put back");
    if (cc_failed == 0)
        printf("ctty: cc: all passed\n");
    return cc_failed != 0;
}

static int group_checks_run, group_checks_failed;

static void group_check(int ok, const char *what)
{
    group_checks_run++;
    if (!ok) {
        group_checks_failed++;
        printf("ctty: group: FAILED: %s (errno %s)\n", what, strerror(errno));
    }
}

/* posix_spawn's SETPGROUP (k45-tty-1). */
static int group_checks(void)
{
#ifdef __linux__
    char *waiter[] = {"sleep", "30", NULL};
#else
    char *waiter[] = {"forever", "sleep", NULL};
#endif
    posix_spawnattr_t attributes;
    pid_t leader = -1, member = -1, plain = -1, refused = -1;
    int status = 0;
    group_check(posix_spawnattr_init(&attributes) == 0 && posix_spawnattr_setflags(&attributes, POSIX_SPAWN_SETPGROUP) == 0 &&
                    posix_spawnattr_setpgroup(&attributes, 0) == 0,
                "the attributes");
    group_check(posix_spawnp(&leader, waiter[0], NULL, &attributes, waiter, environ) == 0, "SETPGROUP 0 started");
    group_check(getpgid(leader) == leader, "the leader leads its own group");
    group_check(posix_spawnattr_setpgroup(&attributes, leader) == 0 &&
                    posix_spawnp(&member, waiter[0], NULL, &attributes, waiter, environ) == 0,
                "a sibling started into the leader's group");
    group_check(getpgid(member) == leader, "the sibling is in the leader's group");
    /* A child started without the flag is in this program's group, and
     * leads none: joining it is EPERM - as joining a number that is no
     * group of this program's session. */
    group_check(posix_spawnp(&plain, waiter[0], NULL, NULL, waiter, environ) == 0, "a child without SETPGROUP");
    group_check(posix_spawnattr_setpgroup(&attributes, plain) == 0 &&
                    posix_spawnp(&refused, waiter[0], NULL, &attributes, waiter, environ) == EPERM,
                "a group nobody leads: EPERM");
    group_check(posix_spawnattr_setpgroup(&attributes, 999999) == 0 &&
                    posix_spawnp(&refused, waiter[0], NULL, &attributes, waiter, environ) == EPERM,
                "a group not in this session: EPERM");
    group_check(kill(-leader, 0) == 0, "kill(-group, 0): the group is there");
    group_check(waitpid(-leader, &status, WNOHANG) == 0, "waitpid(-group, WNOHANG): both still run");
    group_check(killpg(leader, SIGTERM) == 0, "killpg SIGTERM");
    pid_t one = waitpid(-leader, &status, 0);
    int one_ok = WIFSIGNALED(status) && WTERMSIG(status) == SIGTERM;
    pid_t two = waitpid(-leader, &status, 0);
    int two_ok = WIFSIGNALED(status) && WTERMSIG(status) == SIGTERM;
    group_check(((one == leader && two == member) || (one == member && two == leader)) && one_ok && two_ok,
                "the group signal reached both: each ended by SIGTERM, waited for by the group");
    errno = 0;
    group_check(waitpid(-leader, &status, WNOHANG) == -1 && errno == ECHILD, "waitpid(-group) with none left: ECHILD");
    errno = 0;
    group_check(kill(-leader, 0) == -1 && errno == ESRCH, "kill(-group, 0) with none left: ESRCH");
    group_check(waitpid(plain, &status, WNOHANG) == 0, "the child outside the group still runs");
    group_check(waitpid(-getpgrp(), &status, WNOHANG) == 0, "waitpid(-getpgrp(), WNOHANG): it is in this program's group");
    group_check(kill(plain, SIGTERM) == 0 && waitpid(plain, &status, 0) == plain && WIFSIGNALED(status), "and ends by its own kill");
    posix_spawnattr_destroy(&attributes);
    if (group_checks_failed == 0)
        printf("ctty: group: %d checks, all passed\n", group_checks_run);
    return group_checks_failed != 0;
}

int main(int argc, char **argv)
{
    if (argc > 1 && strcmp(argv[1], "cc") == 0)
        return cc_checks();
    if (argc > 1 && strcmp(argv[1], "group") == 0)
        return group_checks();
    printf("ctty: a terminal: in %d out %d err %d\n", isatty(0), isatty(1), isatty(2));
    struct winsize size;
    if (ioctl(1, TIOCGWINSZ, &size) == 0)
        printf("ctty: size %u %u\n", size.ws_row, size.ws_col);
    else
        printf("ctty: no size: %s\n", strerror(errno));

    struct termios before;
    if (tcgetattr(0, &before) != 0) {
        printf("ctty: tcgetattr: %s\n", strerror(errno));
        return 1;
    }
    say_mode("found", &before);

    struct termios raw = before;
    cfmakeraw(&raw);
    if (tcsetattr(0, TCSAFLUSH, &raw) != 0) {
        printf("ctty: tcsetattr: %s\n", strerror(errno));
        return 1;
    }
    struct termios now;
    tcgetattr(0, &now);
    if (now.c_lflag & (ICANON | ECHO | ISIG)) {
        printf("ctty: tcgetattr did not give back what was set\n");
        tcsetattr(0, TCSANOW, &before);
        return 1;
    }
    printf("ctty: raw - type 3 keys\n");
    fflush(stdout);
    unsigned char keys[3];
    int got = 0;
    while (got < 3) {
        ssize_t n = read(0, &keys[got], 1);
        if (n <= 0)
            break;
        got++;
    }
    tcsetattr(0, TCSANOW, &before);
    printf("ctty: keys");
    for (int i = 0; i < got; i++)
        printf(" %02x", keys[i]);
    printf("\n");

    tcgetattr(0, &now);
    say_mode("back", &now);
    /* Not a terminal: a descriptor that is not open. */
    struct termios none;
    if (tcgetattr(9, &none) == 0 || errno != EBADF)
        printf("ctty: descriptor 9 taken for a terminal\n");
    return got == 3 ? 0 : 1;
}
