/* fcntl.h - opening a file. */
#ifndef _FCNTL_H
#define _FCNTL_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

/* One of these: what the descriptor is for. */
#define O_RDONLY 0      /* reading */
#define O_WRONLY 1      /* writing */
#define O_RDWR   2      /* both */
#define O_ACCMODE 3     /* the bits that say which of the three (J86) */

/* And any of these, joined on with |. */
#define O_CREAT  0100   /* make the file if it is not there */
#define O_EXCL   0200   /* with O_CREAT: fail if it is there */
#define O_TRUNC  01000  /* empty it first */
#define O_APPEND 02000  /* every write goes at the end */
/* Each write returns once it is on the disk (write-batch-1: a plain
 * write is otherwise on it within 50 ms, or at fsync). Linux's numbers:
 * O_SYNC includes O_DSYNC's bit; here they mean the same. */
#define O_DSYNC  010000
#define O_SYNC   04010000
#define O_RSYNC  O_SYNC

/* Accepted, and meaning nothing more here: a program cannot replace
 * itself with another (exec), so there is nothing to close on it;
 * files never make a program wait. O_NOFOLLOW is looked at: a name
 * that is itself a symbolic link is not opened, ELOOP (k264-2). */
#define O_NONBLOCK  04000
#define O_NDELAY    O_NONBLOCK
#define O_DIRECTORY 0200000
#define O_NOFOLLOW  0400000
#define O_CLOEXEC   02000000
#define O_NOCTTY    0400

/* For the ...at calls (openat, fstatat, mkdirat, unlinkat, renameat,
 * faccessat, utimensat; journal entry 120): a name is taken from the
 * directory the descriptor is open on - that directory, wherever it has
 * moved - or, with AT_FDCWD, from the current directory. */
#define AT_FDCWD -100
#define AT_SYMLINK_NOFOLLOW 0x100 /* a last symbolic link not followed */
#define AT_REMOVEDIR 0x200        /* unlinkat: remove a directory */
#define AT_EACCESS 0x200          /* faccessat: changes nothing */
#define AT_EMPTY_PATH 0x1000      /* fstatat: "" is the descriptor itself */
#define AT_SYMLINK_FOLLOW 0x400   /* linkat: link what a symbolic link leads to */

/* Opens the file at path. Returns a descriptor - the lowest number
 * not in use - or -1, with the reason in errno.
 *
 * A third argument, with O_CREAT, is the mode of a file it makes: less
 * the umask (J122), as on Unix; kept, never enforced - what a program
 * may do to files is decided by what it was started with (`with
 * files`, `with readonly`), not by the file. */
int open(const char *path, int flags, ...);
/* open, with path taken from the directory dirfd is open on. */
int openat(int dirfd, const char *path, int flags, ...);
/* POSIX's older form: open(path, O_WRONLY | O_CREAT | O_TRUNC, mode). */
int creat(const char *path, mode_t mode);

/* fcntl(fd, command, ...): asks about or changes a descriptor.
 *
 *   F_DUPFD n         dup, to the lowest free number from n up
 *   F_GETFD, F_SETFD  FD_CLOEXEC: a descriptor marked so is not given
 *                     to the programs this one starts (spawn.h)
 *   F_GETFL           the flags it was opened with
 *   F_SETFL           O_APPEND and O_NONBLOCK on or off (the others
 *                     cannot change, as POSIX says)
 *   F_GETLK, F_SETLK, F_SETLKW
 *                     record locks on a range of bytes (locks-1), kept by
 *                     the file service and held by the process, as POSIX
 *                     says: libc sends a key of its own (64 random bits a
 *                     program) with each, so one descriptor's lock is
 *                     never in the way of another of the same program,
 *                     and a close of any descriptor of the file lets go
 *                     of every lock the program holds on it. F_SETLK:
 *                     EAGAIN if another's is in the way; F_SETLKW waits,
 *                     or EDEADLK if that would never end, or EINTR if a
 *                     signal's handler runs meanwhile (the wait is then
 *                     dropped, never granted). F_GETLK's l_pid is -1
 *                     (the service knows the holder's key, not its
 *                     process number) */
#define F_DUPFD 0
#define F_GETFD 1
#define F_SETFD 2
#define F_GETFL 3
#define F_SETFL 4
#define F_GETLK 5
#define F_SETLK 6
#define F_SETLKW 7
#define F_DUPFD_CLOEXEC 1030
#define FD_CLOEXEC 1

#define F_RDLCK 0
#define F_WRLCK 1
#define F_UNLCK 2

struct flock {
    short l_type;
    short l_whence;
    long l_start;
    long l_len;
    int l_pid;
};

int fcntl(int fd, int command, ...);

#ifdef __cplusplus
}
#endif

#endif
