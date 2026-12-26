/* spawn.h - starting programs: posix_spawn and posix_spawnp.
 *
 * A program on TheTaaJ is started from its file, as a new process,
 * through init - as the shell starts them (libc/src/spawn.rs). The
 * program that starts it must have been given the service "init" (the
 * shell's `with programs`); otherwise EPERM.
 *
 * The new program gets its arguments and name (argv), its file, this
 * program's current directory, its services and its descriptors, as
 * Unix's exec leaves them: every one not marked close-on-exec
 * (O_CLOEXEC, FD_CLOEXEC, pipe2) - but no standard input, unless a
 * file action gives it one. A file at 3 or above is handed down by its
 * name, where this program had got to and how it was opened; at 0, 1
 * or 2 it becomes a stream the file service keeps, read from where this
 * program had got to or added to the end. A pipe's end is handed down
 * as itself: the reader sees the end only once every program that was
 * given the write end has closed it - so mark a pipe meant for one
 * program close-on-exec (pipe2(fds, O_CLOEXEC)) and dup2 the end it is
 * to have.
 *
 * File actions are done, in order, on what would be the new program's
 * descriptors - this program's, but without standard input - and it
 * gets what comes out:
 *   adddup2(a, fd, to)    `to` is what `fd` is: this program's
 *                         standard ones, a pipe's end (unistd.h), a
 *                         file open here, or what an earlier action made
 *   addopen(a, fd, path, flags, mode)
 *                         `fd` open on `path`: for 0, 1 and 2 a stream
 *                         the file service keeps - read from the start
 *                         with O_RDONLY (and O_RDWR, for 0), else
 *                         written, from empty with O_TRUNC, at the end
 *                         otherwise; above, the file itself. ENOENT
 *                         without O_CREAT for a file not there. `mode`
 *                         means nothing (no permissions).
 *   addclose(a, fd)       the new program does not get `fd`
 * Attributes: see the flags below.
 * envp is the new program's environment (its environ); NULL passes this
 * program's own. It travels in init's request, so it is small: the
 * arguments and it, with the names, in 1024 bytes (else E2BIG). 
 *
 * Wait for it with waitpid (sys/wait.h). */

#ifndef _SPAWN_H
#define _SPAWN_H

#include <sys/types.h>
#include <signal.h>
/* struct sched_param and the SCHED_* policies (POSIX: spawn.h shall
 * define sched_param as sched.h does). */
#include <sched.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    int __actions;
    int __pad;
    void *__list; /* the actions, kept by the library: destroy frees it */
    int __reserved[4];
} posix_spawn_file_actions_t;

typedef struct {
    int __flags;
    int __group;        /* POSIX_SPAWN_SETPGROUP's */
    int __mask[2];      /* POSIX_SPAWN_SETSIGMASK's sigset_t */
    int __defaults[2];  /* POSIX_SPAWN_SETSIGDEF's sigset_t */
    int __policy;       /* POSIX_SPAWN_SETSCHEDULER's */
    int __priority;     /* the sched_param both scheduling flags use */
} posix_spawnattr_t;

/* posix_spawnattr_setflags' flags. A new program here starts with every
 * signal at its default and none blocked, as its own process group and
 * session, as user and group 0: SETSIGDEF, SETSID and RESETIDS ask what
 * is so; SETSIGMASK can give only the empty mask, SETPGROUP only the
 * child's own group (0) - posix_spawn refuses any other (ENOSYS, EPERM).
 *
 * SETSCHEDULER: the new program runs with the attributes' policy and
 * sched_param; SETSCHEDPARAM alone: with their sched_param in this
 * process's policy. SCHED_OTHER takes priority 0 (the default every new
 * program has), SCHED_FIFO and SCHED_RR 1..99 (sched.h) - anything else
 * is posix_spawn's EINVAL, and a priority above this program's ceiling
 * its EPERM (for anything the shell starts: every real-time one), with
 * nothing started. Given before the program's first instruction: it is
 * started stopped, given its priority, then let go. Without either flag
 * the new program inherits this process's policy and priority, as POSIX
 * says: its nice, or its real-time priority and SCHED_FIFO or SCHED_RR
 * (then started stopped too) - within this program's ceiling, else the
 * default. */
#define POSIX_SPAWN_RESETIDS      0x01
#define POSIX_SPAWN_SETPGROUP     0x02
#define POSIX_SPAWN_SETSIGDEF     0x04
#define POSIX_SPAWN_SETSIGMASK    0x08
#define POSIX_SPAWN_SETSCHEDPARAM 0x10
#define POSIX_SPAWN_SETSCHEDULER  0x20
#define POSIX_SPAWN_SETSID        0x80

int posix_spawn(pid_t *pid, const char *path, const posix_spawn_file_actions_t *actions,
                const posix_spawnattr_t *attributes, char *const argv[], char *const envp[]);
/* As posix_spawn, but a name with no '/' is a command: a file in the
 * root, as the shell runs it. */
int posix_spawnp(pid_t *pid, const char *file, const posix_spawn_file_actions_t *actions,
                 const posix_spawnattr_t *attributes, char *const argv[], char *const envp[]);

int posix_spawn_file_actions_init(posix_spawn_file_actions_t *actions);
int posix_spawn_file_actions_destroy(posix_spawn_file_actions_t *actions);
int posix_spawn_file_actions_addopen(posix_spawn_file_actions_t *actions, int descriptor, const char *path,
                                     int flags, mode_t mode);
int posix_spawn_file_actions_addclose(posix_spawn_file_actions_t *actions, int descriptor);
/* glibc's: the new program gets none of the descriptors from `descriptor`
 * up, but what later actions give it (K264: Python's close_fds). */
int posix_spawn_file_actions_addclosefrom_np(posix_spawn_file_actions_t *actions, int descriptor);
int posix_spawn_file_actions_adddup2(posix_spawn_file_actions_t *actions, int from, int to);
/* TheTaaJ's own (journal entry 120): the new program's whole tree is
 * the directory path names - "/" is that directory - and it is given
 * no other way to the files: a sandbox made of what it is handed. */
int posix_spawn_file_actions_addroot_np(posix_spawn_file_actions_t *actions, const char *path);

/* The new program's current directory: `path`, from the one before
 * (POSIX 2024; glibc's _np name too). A relative path to the program
 * is from there. */
int posix_spawn_file_actions_addchdir(posix_spawn_file_actions_t *actions, const char *path);
int posix_spawn_file_actions_addchdir_np(posix_spawn_file_actions_t *actions, const char *path);

int posix_spawnattr_init(posix_spawnattr_t *attributes);
int posix_spawnattr_destroy(posix_spawnattr_t *attributes);
int posix_spawnattr_setflags(posix_spawnattr_t *attributes, short flags);
int posix_spawnattr_getflags(const posix_spawnattr_t *attributes, short *flags);
int posix_spawnattr_setpgroup(posix_spawnattr_t *attributes, pid_t group);
int posix_spawnattr_getpgroup(const posix_spawnattr_t *attributes, pid_t *group);
int posix_spawnattr_setsigmask(posix_spawnattr_t *attributes, const sigset_t *mask);
int posix_spawnattr_getsigmask(const posix_spawnattr_t *attributes, sigset_t *mask);
int posix_spawnattr_setsigdefault(posix_spawnattr_t *attributes, const sigset_t *set);
int posix_spawnattr_getsigdefault(const posix_spawnattr_t *attributes, sigset_t *set);
/* EINVAL for a policy other than SCHED_OTHER, SCHED_FIFO, SCHED_RR. */
int posix_spawnattr_setschedpolicy(posix_spawnattr_t *attributes, int policy);
int posix_spawnattr_getschedpolicy(const posix_spawnattr_t *attributes, int *policy);
/* Any priority: whether it suits the policy is posix_spawn's EINVAL. */
int posix_spawnattr_setschedparam(posix_spawnattr_t *attributes, const struct sched_param *param);
int posix_spawnattr_getschedparam(const posix_spawnattr_t *attributes, struct sched_param *param);

#ifdef __cplusplus
}
#endif

#endif
