/* cstay - a program that will not go when its session ends
   (login-screen-1): it ignores SIGTERM and SIGHUP, and starts a second
   cstay ("cstay child") that does the same in a process group of its
   own (setpgid: a group set apart, which a signal to the job no longer
   reaches), so that Log off has something to end that asks for more
   than SIGTERM. Each says its pid, then waits for ever. Built for
   login64-test alone. */

#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

extern char **environ;

static void stay(const char *who)
{
    signal(SIGTERM, SIG_IGN);
    signal(SIGHUP, SIG_IGN);
    printf("cstay: %s %d stays\n", who, (int)getpid());
    fflush(stdout);
    for (;;)
        pause();
}

int main(int argc, char **argv)
{
    if (argc > 1 && strcmp(argv[1], "child") == 0) {
        if (setpgid(0, 0) != 0)
            printf("cstay: FAILED: setpgid\n");
        stay("child");
    }
    char *child_argv[] = {argv[0], "child", NULL};
    pid_t child;
    if (posix_spawn(&child, "/bin/cstay", NULL, NULL, child_argv, environ) != 0) {
        printf("cstay: FAILED: posix_spawn\n");
        return 1;
    }
    stay("parent");
    return 0;
}
