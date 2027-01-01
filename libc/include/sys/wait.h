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

/* waitpid's options: WNOHANG - do not wait; WUNTRACED - report a child
 * stopped by a signal too; WCONTINUED - and one continued by SIGCONT
 * (K45, job control). With WNOHANG, 0 if nothing asked for has happened
 * (waitpid-events-2). */
#define WNOHANG 1
#define WUNTRACED 2
/* waitid's options: which changes to report - WEXITED, WSTOPPED,
 * WCONTINUED, at least one - and WNOWAIT: report an end, but leave the
 * child to be waited for again (a stop or a continue is told once). */
#define WSTOPPED 2
#define WEXITED 4
#define WCONTINUED 8
#define WNOWAIT 0x01000000

/* What a status says: Linux's encoding. */
#define WEXITSTATUS(s) (((s) & 0xff00) >> 8)
#define WTERMSIG(s) ((s) & 0x7f)
#define WSTOPSIG(s) WEXITSTATUS(s)
#define WIFEXITED(s) (WTERMSIG(s) == 0)
#define WIFSIGNALED(s) (((signed char)(((s) & 0x7f) + 1) >> 1) > 0)
#define WIFSTOPPED(s) (((s) & 0xff) == 0x7f)
/* A stopped child's status is (signal << 8) | 0x7f, a continued one's
 * 0xffff (Linux's): reported only to WUNTRACED and WCONTINUED. No core
 * is ever dumped, so WCOREDUMP is never true. */
#define WIFCONTINUED(s) ((s) == 0xffff)
#define WCOREDUMP(s) ((s) & 0x80)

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
