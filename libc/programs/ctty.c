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
 *   ctty: poll - type 1 key                  VMIN 0 VTIME 0, read 3 s later
 *   ctty: poll: 1 byte at the first read     (k45-tty-1's review)
 *   ctty: erase before eof (# both) - type a line
 *                                            a b # c Enter
 *   ctty: erase before eof: ac
 *   ctty: kill ^H, erase DEL - type a line   a b ctrl-h c Enter
 *   ctty: kill ^H, erase DEL: c
 *   ctty: no iexten - type a line            a b spc c d ctrl-w Enter
 *   ctty: no iexten: ab cd
 *   ctty: vmin bs - type a line              a b ctrl-h c Enter, VMIN 8
 *   ctty: vmin bs: ac                        (k45-tty-1's second review)
 *   ctty: eof ^E - type a ctrl-d b ctrl-e, then ctrl-e
 *   ctty: eof ^E: ab, then the end           last: the end is for good
 *   ctty: cc: all passed
 *
 * `ctty group` (k45-tty-1): posix_spawn's POSIX_SPAWN_SETPGROUP - a
 * child that leads a group, a sibling started into it, killpg reaching
 * both, waitpid by the group; joining any other group refused (EPERM).
 * Started with programs (`with programs ctty group`):
 *
 *   ctty: group: N checks, all passed
 *
 * The review's checks are among them: no child's number is this
 * program's group, kill(-getpgrp()) and killpg(0) reach this program and
 * its children in no other group, waitid(P_PGID), waitpid(0), and a group
 * that lives on in a grandchild after its members were waited for.
 *
 * `ctty giveback` (k45-tty-1's second review): one byte of a typed line
 * read, then an exec - the next program reads the rest of the line.
 * Started with programs (an exec reads /bin/ctty and asks init):
 *
 *   ctty: giveback - type a line             x y z Enter
 *   ctty: giveback: yz
 *
 * `ctty inject` (k45-tty-1's third review, TheTaaJ only): a give-back
 * of bytes the shell never sent - a line for the prompt, and one far
 * longer than a piece - which the shell refuses (and says so); the
 * prompt must never run the line (the boot looks for its output):
 *
 *   ctty: inject: sent
 *
 * `ctty inject late` sends it after 3 seconds - long enough to be
 * stopped (Ctrl+Z) and sent to the background (`bg`) first:
 *
 *   ctty: inject - waiting                   ctrl-z, then bg
 *   ctty: inject: sent late
 *
 * `ctty failexec` (the third review): one byte of a line read, then an
 * exec that fails (ENOENT); the program goes on reading the rest, and
 * then asks for a new line:
 *
 *   ctty: failexec - type a line             a b c Enter
 *   ctty: failexec - type another            d Enter
 *   ctty: failexec: bc, then d
 *
 * `ctty guess` (the fifth review, with programs): a line read whole,
 * then an exec; the program after it gives back the line's last byte
 * and its Enter, a guess at what the one before read - which the shell
 * refuses, as the exec ended the record of what was sent:
 *
 *   ctty: guess - type a line                a b c Enter
 *   ctty: guess: sent
 *
 * `ctty stop` (k45-tty-1's review): a raw mode with VINTR ^X, stopped by
 * Ctrl+Z and brought back by `fg` - the mode and the characters still
 * the program's (TheTaaJ only: on Linux the terminal keeps them anyway):
 *
 *   ctty: stop - type ctrl-z, then fg
 *   ctty: stop: back - raw, key 71
 *   ctty: stop: SIGINT from ^X
 *   ctty: stop: all passed
 *
 * Both build on Linux too (cc -o ctty ctty.c), where the same checks
 * hold (k45-tty-1's journal: run there in a pseudo-terminal). */

#include <errno.h>
#include <limits.h>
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

static volatile sig_atomic_t got_int, got_quit, got_usr1;
static void on_int(int signal) { (void)signal; got_int = 1; }
static void on_quit(int signal) { (void)signal; got_quit = 1; }
static void on_usr1(int signal) { (void)signal; got_usr1 = 1; }
/* argv[0], for starting this program again (`ctty nothing`, `ctty spawner`). */
static char *self_name = "ctty";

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

    /* VMIN 0, VTIME 0 (the review): a key typed before the read is there
     * at its first try - not only from the second on. */
    t = before;
    t.c_lflag &= ~(tcflag_t)(ICANON | ECHO);
    t.c_cc[VMIN] = 0;
    t.c_cc[VTIME] = 0;
    tcsetattr(0, TCSANOW, &t);
    prompt("poll - type 1 key");
    struct timespec three = {3, 0};
    nanosleep(&three, NULL);
    n = read(0, buffer, sizeof buffer);
    snprintf(said, sizeof said, "VMIN 0 VTIME 0: the first read %zd bytes", n);
    judge(n == 1 && buffer[0] == 'p', "poll: 1 byte at the first read", said);

    /* The editing keys before VEOF (the review: Linux's order): '#' both
     * VERASE and VEOF erases. */
    t = before;
    t.c_cc[VERASE] = '#';
    t.c_cc[VEOF] = '#';
    tcsetattr(0, TCSANOW, &t);
    prompt("erase before eof (# both) - type a line");
    memset(first, 0, sizeof first);
    n = read(0, first, sizeof first - 1);
    judge(n == 3 && memcmp(first, "ac\n", 3) == 0, "erase before eof: ac", "with '#' VERASE and VEOF, '#' did not erase");

    /* BS and DEL apart (the review): VKILL ^H, VERASE DEL - ^H kills. */
    t = before;
    t.c_cc[VERASE] = 0x7f;
    t.c_cc[VKILL] = 0x08;
    tcsetattr(0, TCSANOW, &t);
    prompt("kill ^H, erase DEL - type a line");
    memset(first, 0, sizeof first);
    n = read(0, first, sizeof first - 1);
    judge(n == 2 && memcmp(first, "c\n", 2) == 0, "kill ^H, erase DEL: c", "with VKILL ^H and VERASE DEL, ^H did not kill the line");

    /* No IEXTEN (the review): VWERASE is no key. TheTaaJ's terminal drops
     * the control key in a canonical line, Linux's keeps it. */
    t = before;
    t.c_lflag &= ~(tcflag_t)IEXTEN;
    tcsetattr(0, TCSANOW, &t);
    prompt("no iexten - type a line");
    memset(first, 0, sizeof first);
    n = read(0, first, sizeof first - 1);
    int kept = (n == 6 && memcmp(first, "ab cd\n", 6) == 0) || (n == 7 && memcmp(first, "ab cd\x17\n", 7) == 0);
    judge(kept, "no iexten: ab cd", "without IEXTEN, ^W erased a word");

    /* VMIN is a number, not a key (the second review): VMIN 8 in the
     * canonical mode leaves Backspace's BS erasing - TheTaaJ's VERASE
     * takes both of the key's codes; Linux's tells them apart, so there
     * ^H is a byte of the line. */
    t = before;
    t.c_cc[VMIN] = 0x08;
    tcsetattr(0, TCSANOW, &t);
    prompt("vmin bs - type a line");
    memset(first, 0, sizeof first);
    n = read(0, first, sizeof first - 1);
#ifdef __linux__
    int erased = n == 5 && memcmp(first, "ab\bc\n", 5) == 0;
#else
    int erased = n == 3 && memcmp(first, "ac\n", 3) == 0;
#endif
    judge(erased, "vmin bs: ac", "with VMIN 8, BS did not erase");

    /* Last: the end of the input is for good here - TheTaaJ's shell
     * closes the program's keyboard at it (k45-tty-1's review's run).
     * VEOF ^E: Ctrl+D no end of anything; ^E sends the half line, then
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
#ifndef __linux__
/* libc's test hook (spawn.rs): the next child's number, the old one back. */
extern int __taaj_test_next_child(int next);
#endif

static void group_check(int ok, const char *what)
{
    group_checks_run++;
    if (!ok) {
        group_checks_failed++;
        printf("ctty: group: FAILED: %s (errno %s)\n", what, strerror(errno));
    }
}

#ifdef __linux__
static char *waiter[] = {"sleep", "30", NULL};
#else
static char *waiter[] = {"forever", "sleep", NULL};
#endif

/* `ctty spawner`: starts a waiter, in its own group, and ends - the
 * waiter lives on (the review's check: a group with a grandchild in it). */
static int spawner(void)
{
    pid_t child;
    return posix_spawnp(&child, waiter[0], NULL, NULL, waiter, environ) == 0 ? 0 : 1;
}

/* Whether `child` was ended by `signal`, waited for. */
static int ended_by(pid_t child, int signal)
{
    int status = 0;
    return waitpid(child, &status, 0) == child && WIFSIGNALED(status) && WTERMSIG(status) == signal;
}

/* The review's checks (k45-tty-1): a group's number never this
 * program's own, this program's group as POSIX's, waitid by group, and a
 * group alive while a grandchild is in it. */
static void group_review_checks(posix_spawnattr_t *attributes)
{
    int status = 0;
    struct sigaction action;
    memset(&action, 0, sizeof action);
    sigemptyset(&action.sa_mask);
    action.sa_handler = on_usr1;
    sigaction(SIGUSR1, &action, NULL);
    char *nothing[] = {self_name, "nothing", NULL};
    /* Children until the next one's number would be this program's own,
     * if children's numbers count up below it (they did: libc's from 2,
     * the kernel's pid in the same numbers) - then a group leader. */
    pid_t last = 0;
    for (int i = 0; i < 1000; i++) {
        if (posix_spawnp(&last, nothing[0], NULL, NULL, nothing, environ) != 0 || waitpid(last, &status, 0) != last)
            break;
        if (last >= getpid() - 1)
            break;
    }
    pid_t leader = -1, plain = -1, joined = -1;
    posix_spawnattr_setpgroup(attributes, 0);
    group_check(posix_spawnp(&leader, waiter[0], NULL, attributes, waiter, environ) == 0, "review: a leader");
    group_check(leader != getpgrp(), "review: a leader's number is not this program's group");
    group_check(posix_spawnp(&plain, waiter[0], NULL, NULL, waiter, environ) == 0, "review: a plain child");
    group_check(getpgid(plain) == getpgrp(), "review: getpgid of a child without SETPGROUP is this program's group");
    errno = 0;
    group_check(waitpid(0, &status, WNOHANG) == 0, "review: waitpid(0) sees the plain child");
    /* kill(-getpgrp()): this program and the plain child, not the group. */
    got_usr1 = 0;
    group_check(kill(-getpgrp(), SIGUSR1) == 0, "review: kill(-getpgrp(), SIGUSR1)");
    group_check(waited_for(&got_usr1), "review: kill(-getpgrp()) reached this program");
    group_check(ended_by(plain, SIGUSR1), "review: kill(-getpgrp()) reached the plain child");
    group_check(waitpid(leader, &status, WNOHANG) == 0, "review: kill(-getpgrp()) did not reach the other group");
    errno = 0;
    group_check(waitpid(0, &status, WNOHANG) == -1 && errno == ECHILD, "review: waitpid(0) with only another group's child: ECHILD");
    /* killpg(0): the same. */
    got_usr1 = 0;
    group_check(posix_spawnp(&plain, waiter[0], NULL, NULL, waiter, environ) == 0, "review: another plain child");
    group_check(killpg(0, SIGUSR1) == 0, "review: killpg(0, SIGUSR1)");
    group_check(waited_for(&got_usr1), "review: killpg(0) reached this program");
    group_check(ended_by(plain, SIGUSR1), "review: killpg(0) reached the plain child");
    group_check(waitpid(leader, &status, WNOHANG) == 0, "review: killpg(0) did not reach the other group");
    /* SETPGROUP getpgrp(): this program's group, not the leader's. */
    posix_spawnattr_setpgroup(attributes, getpgrp());
    group_check(posix_spawnp(&joined, waiter[0], NULL, attributes, waiter, environ) == 0, "review: SETPGROUP getpgrp() started");
    group_check(getpgid(joined) == getpgrp(), "review: SETPGROUP getpgrp() is in this program's group");
    group_check(killpg(leader, SIGTERM) == 0, "review: killpg(leader)");
    siginfo_t info;
    memset(&info, 0, sizeof info);
    group_check(waitid(P_PGID, (id_t)leader, &info, WEXITED) == 0 && info.si_pid == leader && info.si_code == CLD_KILLED,
                "review: waitid(P_PGID) waits for the group's child");
    group_check(waitpid(joined, &status, WNOHANG) == 0, "review: the child in this program's group still runs");
    group_check(kill(joined, SIGTERM) == 0 && ended_by(joined, SIGTERM), "review: and ends by its own kill");
    /* A group with a grandchild in it lives on after its member ends. */
    char *spawning[] = {self_name, "spawner", NULL};
    pid_t helper = -1;
    posix_spawnattr_setpgroup(attributes, 0);
    group_check(posix_spawnp(&helper, spawning[0], NULL, attributes, spawning, environ) == 0, "review: a helper that leaves a grandchild");
    group_check(waitpid(helper, &status, 0) == helper && WIFEXITED(status) && WEXITSTATUS(status) == 0, "review: the helper ended");
    group_check(kill(-helper, 0) == 0, "review: its group lives on in the grandchild");
    group_check(killpg(helper, SIGTERM) == 0, "review: killpg reaches the grandchild's group");
    int gone = 0;
    struct timespec tick = {0, 20000000};
    for (int i = 0; i < 250 && !gone; i++) {
        errno = 0;
        gone = kill(-helper, 0) == -1 && errno == ESRCH;
        if (!gone)
            nanosleep(&tick, NULL);
    }
    group_check(gone, "review: the group is gone once the grandchild ended");
#ifndef __linux__
    /* The second review: a child's number is never this program's pid,
     * even where the numbers meet (a kernel pid from 2^30 up), and none
     * is given once they would wrap. Through libc's test hook. */
    int saved = __taaj_test_next_child(getpid());
    pid_t same = -1;
    group_check(posix_spawnp(&same, nothing[0], NULL, NULL, nothing, environ) == 0 && same != getpid(),
                "second review: a child's number is never this program's pid");
    group_check(waitpid(same, &status, 0) == same, "second review: that child waited for");
    __taaj_test_next_child(INT_MAX - 8);
    pid_t none = -1;
    group_check(posix_spawnp(&none, nothing[0], NULL, NULL, nothing, environ) == EAGAIN, "second review: no number left: EAGAIN");
    __taaj_test_next_child(saved);
#endif
}

/* posix_spawn's SETPGROUP (k45-tty-1). */
static int group_checks(void)
{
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
    group_review_checks(&attributes);
    posix_spawnattr_destroy(&attributes);
    /* Said either way, last: the boot test types its next line after it. */
    if (group_checks_failed == 0)
        printf("ctty: group: %d checks, all passed\n", group_checks_run);
    else
        printf("ctty: group: %d checks, %d failed\n", group_checks_run, group_checks_failed);
    return group_checks_failed != 0;
}

/* `ctty stop` (the review): the mode and the characters a program set
 * are its own again after Ctrl+Z and `fg`. */
static int stop_checks(void)
{
    struct termios before, t;
    unsigned char key = 0;
    if (tcgetattr(0, &before) != 0) {
        printf("ctty: tcgetattr: %s\n", strerror(errno));
        return 1;
    }
    struct sigaction action;
    memset(&action, 0, sizeof action);
    sigemptyset(&action.sa_mask);
    action.sa_handler = on_int;
    sigaction(SIGINT, &action, NULL);
    t = before;
    t.c_lflag &= ~(tcflag_t)(ICANON | ECHO);
    t.c_cc[VMIN] = 1;
    t.c_cc[VTIME] = 0;
    t.c_cc[VINTR] = 0x18;
    tcsetattr(0, TCSANOW, &t);
    prompt("stop - type ctrl-z, then fg");
    ssize_t n = read(0, &key, 1);
    char said[64];
    snprintf(said, sizeof said, "stop: back - %zd bytes, key %02x", n, key);
    judge(n == 1 && key == 'q', "stop: back - raw, key 71", said);
    judge(waited_for(&got_int), "stop: SIGINT from ^X", "after fg, ^X as VINTR sent no SIGINT");
    tcsetattr(0, TCSANOW, &before);
    if (cc_failed == 0)
        printf("ctty: stop: all passed\n");
    return cc_failed != 0;
}

/* `ctty giveback` (the second review): one byte of a line read, then an
 * exec; `ctty givenback`, the program after it, reads the rest within 3
 * seconds (raw, VMIN 0 VTIME 30, so that a lost rest is a failure, not a
 * wait for ever). */
static int giveback(void)
{
    char key = 0;
    prompt("giveback - type a line");
    if (read(0, &key, 1) != 1 || key != 'x') {
        printf("ctty: giveback: FAILED: the first byte was %02x\n", (unsigned char)key);
        return 1;
    }
    char *next[] = {self_name, "givenback", NULL};
#ifdef __linux__
    execvp(next[0], next);
#else
    execv("/bin/ctty", next); /* where the disk keeps programs, as cexec */
#endif
    printf("ctty: giveback: FAILED: exec: %s\n", strerror(errno));
    return 1;
}

static int givenback(void)
{
    struct termios before, t;
    char rest[16];
    memset(rest, 0, sizeof rest);
    tcgetattr(0, &before);
    t = before;
    t.c_lflag &= ~(tcflag_t)(ICANON | ECHO);
    t.c_cc[VMIN] = 0;
    t.c_cc[VTIME] = 30;
    tcsetattr(0, TCSANOW, &t);
    ssize_t n = read(0, rest, sizeof rest - 1);
    tcsetattr(0, TCSANOW, &before);
    if (n == 3 && memcmp(rest, "yz\n", 3) == 0) {
        printf("ctty: giveback: yz\n");
        return 0;
    }
    printf("ctty: giveback: FAILED: after the exec %zd bytes\n", n);
    return 1;
}

#ifndef __linux__
extern int __taaj_test_give_back(const char *bytes, size_t length);
#endif

/* `ctty inject` (the third review): the line is made of two halves so
 * that its output, a line "INJECTED", is printed by nothing else. */
static int inject(int late)
{
    if (late) {
        prompt("inject - waiting");
        struct timespec three = {3, 0};
        nanosleep(&three, NULL);
    }
#ifdef __linux__
    printf(late ? "ctty: inject: sent late\n" : "ctty: inject: sent\n");
    return 0;
#else
    static char big[16000];
    memset(big, 'z', sizeof big);
    char line[32];
    snprintf(line, sizeof line, "echo %s%s\r", "INJ", "ECTED");
    int sent = __taaj_test_give_back(big, sizeof big) == 0 && __taaj_test_give_back(line, strlen(line)) == 0;
    /* Still running while the shell reads both: a job's input is
     * closed, unread, once the job ends (the fifth round's
     * aarch64-keys-test lost the second this way in the foreground). */
    struct timespec two = {2, 0};
    nanosleep(&two, NULL);
    printf(!sent ? "ctty: inject: FAILED: not sent\n" : late ? "ctty: inject: sent late\n" : "ctty: inject: sent\n");
    return !sent;
#endif
}

static int guess(void)
{
    char line[16];
    prompt("guess - type a line");
    ssize_t n = read(0, line, sizeof line);
    if (n != 4 || memcmp(line, "abc\n", 4) != 0) {
        printf("ctty: guess: FAILED: read %zd bytes\n", n);
        return 1;
    }
    char *next[] = {self_name, "guessed", NULL};
#ifdef __linux__
    execvp(next[0], next);
#else
    execv("/bin/ctty", next);
#endif
    printf("ctty: guess: FAILED: exec: %s\n", strerror(errno));
    return 1;
}

static int guessed(void)
{
#ifndef __linux__
    if (__taaj_test_give_back("c\n", 2) != 0) {
        printf("ctty: guess: FAILED: not sent\n");
        return 1;
    }
    struct timespec two = {2, 0}; /* read before the job ends, as inject */
    nanosleep(&two, NULL);
#endif
    printf("ctty: guess: sent\n");
    return 0;
}

static int failexec(void)
{
    char key = 0;
    prompt("failexec - type a line");
    if (read(0, &key, 1) != 1 || key != 'a') {
        printf("ctty: failexec: FAILED: the first byte was %02x\n", (unsigned char)key);
        return 1;
    }
    char *next[] = {"no-such-program", NULL};
    execv("/bin/no-such-program", next);
    if (errno != ENOENT) {
        printf("ctty: failexec: FAILED: exec: %s\n", strerror(errno));
        return 1;
    }
    char rest[16];
    memset(rest, 0, sizeof rest);
    ssize_t n = read(0, rest, sizeof rest - 1);
    if (n != 3 || memcmp(rest, "bc\n", 3) != 0) {
        printf("ctty: failexec: FAILED: after the exec %zd bytes\n", n);
        return 1;
    }
    prompt("failexec - type another");
    memset(rest, 0, sizeof rest);
    n = read(0, rest, sizeof rest - 1);
    if (n != 2 || memcmp(rest, "d\n", 2) != 0) {
        printf("ctty: failexec: FAILED: the next line %zd bytes\n", n);
        return 1;
    }
    printf("ctty: failexec: bc, then d\n");
    return 0;
}

int main(int argc, char **argv)
{
    if (argc > 0 && argv[0])
        self_name = argv[0];
    if (argc > 1 && strcmp(argv[1], "cc") == 0)
        return cc_checks();
    if (argc > 1 && strcmp(argv[1], "group") == 0)
        return group_checks();
    if (argc > 1 && strcmp(argv[1], "stop") == 0)
        return stop_checks();
    if (argc > 1 && strcmp(argv[1], "nothing") == 0)
        return 0;
    if (argc > 1 && strcmp(argv[1], "giveback") == 0)
        return giveback();
    if (argc > 1 && strcmp(argv[1], "givenback") == 0)
        return givenback();
    if (argc > 1 && strcmp(argv[1], "inject") == 0)
        return inject(argc > 2 && strcmp(argv[2], "late") == 0);
    if (argc > 1 && strcmp(argv[1], "failexec") == 0)
        return failexec();
    if (argc > 1 && strcmp(argv[1], "guess") == 0)
        return guess();
    if (argc > 1 && strcmp(argv[1], "guessed") == 0)
        return guessed();
    if (argc > 1 && strcmp(argv[1], "spawner") == 0)
        return spawner();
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
