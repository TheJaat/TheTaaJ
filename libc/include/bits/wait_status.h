/* bits/wait_status.h - waitpid's options and the macros that read a
 * status (sys/wait.h's), alone: stdlib.h gives them too, as POSIX says
 * (system's status is one). */
#ifndef _BITS_WAIT_STATUS_H
#define _BITS_WAIT_STATUS_H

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

#endif
