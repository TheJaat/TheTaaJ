#!/bin/sh
# killpg-host-test.sh SIGNAL_C OUT_DIR: a host check of libc/c/signal.c's
# kill and killpg (k261-macros-1) - the two functions cut out of the
# file, with stand-ins for what they call: the caller is process 100, its
# children 7 and 1 (1, so that kill(-1) and killpg(1) are seen not to
# signal a child numbered 1); since k45-tty-1 (stack-night-2) a negative
# number is a process group's, the caller's own 100 or child 7's. Run by `make libc-test`; built with UBSan
# (-INT_MIN must never be computed).
set -eu
SRC=${1:?libc/c/signal.c}
D=${2:?an output directory}
mkdir -p "$D"
{
cat <<'H'
#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <sys/types.h>
#define NSIG 65
static int me = 100, sent_self, sent_child, child_id;
static pid_t getpid_(void) { return me; }
#define getpid getpid_
static int __taaj_signal_self(int s) { sent_self = s; return 0; }
static int __taaj_signal_child(int id, int s) { if (id != 7 && id != 1) return ESRCH; sent_child = s; child_id = id; return 0; }
/* Process groups (k45-tty-1): the caller's own, 100, and its child 7's,
 * started with POSIX_SPAWN_SETPGROUP; signal 0 only asks (spawn.rs's
 * __taaj_signal_group). */
static int sent_group, group_id;
static pid_t getpgrp(void) { return me; }
static int __taaj_signal_group(int g, int s) { if (g != me && g != 7) return ESRCH; if (s) { sent_group = s; group_id = g; } return 0; }
#define kill kill_
#define killpg killpg_
H
sed -n '/^int kill(pid_t process, int signal)$/,/^}$/p' "$SRC"
sed -n '/^int killpg(pid_t group, int signal)$/,/^}$/p' "$SRC"
cat <<'H'
static int bad;
#define T(c, w) do { if (!(c)) { printf("FAIL: %s\n", w); bad++; } } while (0)
int main(void)
{
    T(killpg(-1, 10) == -1 && errno == EINVAL, "negative group EINVAL");
    T(killpg(INT_MIN, 10) == -1 && errno == EINVAL, "INT_MIN group EINVAL");
    sent_self = 0; T(killpg(0, 10) == 0 && sent_self == 10, "group 0 is the caller");
    sent_self = 0; T(killpg(100, 12) == 0 && sent_self == 12, "own group");
    sent_self = 0; T(kill(-100, 15) == 0 && sent_self == 15, "kill -own");
    sent_group = 0; T(killpg(7, 19) == 0 && sent_group == 19 && group_id == 7, "child's group");
    sent_group = 0; T(kill(-7, 18) == 0 && sent_group == 18 && group_id == 7, "kill -child's group");
    sent_group = 0; T(killpg(0, 10) == 0 && sent_group == 10 && group_id == 100, "group 0 signals the group's members too");
    T(killpg(8, 15) == -1 && errno == ESRCH, "nobody's group ESRCH");
    T(kill(INT_MIN, 0) == -1 && errno == ESRCH, "kill INT_MIN ESRCH");
    T(killpg(7, NSIG) == -1 && errno == EINVAL, "bad signal EINVAL");
    T(killpg(7, -1) == -1 && errno == EINVAL, "negative signal EINVAL");
    sent_group = 0; T(killpg(7, 0) == 0 && sent_group == 0, "signal 0 only asks");
    T(kill(-1, 15) == -1 && errno == ESRCH, "kill -1 as before: ESRCH");
    T(killpg(1, 15) == -1 && errno == ESRCH, "killpg 1 is kill -1");
    printf(bad ? "%d failed\n" : "all passed\n", bad);
    return bad != 0;
}
H
} > "$D/kp.c"
clang -fsanitize=undefined -fno-sanitize-recover -Wall -o "$D/kp" "$D/kp.c" && "$D/kp"
