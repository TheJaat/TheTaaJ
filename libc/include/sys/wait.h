/* sys/wait.h - waiting for a child process to end.
 *
 * A child is a program this one started (posix_spawn, system, popen):
 * there is no fork. When one ends, this program is sent SIGCHLD, which
 * does nothing unless caught. */

#ifndef _SYS_WAIT_H
#define _SYS_WAIT_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The options and what a status says (bits/wait_status.h): stdlib.h
 * gives them too, as POSIX says. */
#include <bits/wait_status.h>

pid_t waitpid(pid_t process, int *status, int options);
pid_t wait(int *status);

/* waitid: which children - any, one by number, or those in a process
 * group (P_PGID, k45-tty-1: a group posix_spawn's POSIX_SPAWN_SETPGROUP
 * made, or 0 or getpgrp() for the caller's own). */
typedef enum { P_ALL = 0, P_PID = 1, P_PGID = 2 } idtype_t;

#include <signal.h>
int waitid(idtype_t type, id_t id, siginfo_t *info, int options);

struct rusage;
pid_t wait3(int *status, int options, struct rusage *usage);
pid_t wait4(pid_t process, int *status, int options, struct rusage *usage);

#ifdef __cplusplus
}
#endif

#endif
