/* sys/stat.h - what a file is: stat, fstat, lstat; and mkdir.
 *
 * TheTaaJ's file system keeps a name, a kind (file, directory or - since
 * TaajFS version 8 - symbolic link), a size, a change stamp, the time of
 * the last change (since version 6), and (since version 8, J76) an
 * owner, a group, permissions and the times of the last change of any
 * kind and the last read. A store that keeps no metadata (/tmp, or a disk
 * not yet raised) says the defaults. So of struct stat:
 *
 *   st_mode    S_IFREG, S_IFDIR or S_IFLNK, and the permissions as kept
 *              (0644, 0755, 0777 by default). Kept, not enforced: the
 *              file service decides what a program may do, by what it
 *              was given; the bits wait for users (K108)
 *   st_size    the size in bytes
 *   st_ino     a number for the file, made from its whole path: two
 *              paths to the same file give the same number, and two
 *              files different ones (unless their paths' 64-bit hashes
 *              collide). There are no hard links, so a path is a file.
 *   st_dev     1 for every file: there is one file system
 *   st_nlink   1 (2 for a directory on version 8)
 *   st_blksize 4096, and st_blocks the size in 512-byte blocks
 *   the times  st_mtim the time the file last changed, to the
 *              nanosecond, from the clock of whoever wrote it (TheTaaJ's,
 *              or the host's tool). The disk never gives a later change
 *              an earlier time, so of two files the one changed later has
 *              the later st_mtim, which is what make asks. A file not
 *              changed since its disk began keeping times has only its
 *              change stamp, told as that many seconds - a date in 1970,
 *              before every real time - and never 0 (make would think the
 *              file missing); a directory is 1. st_ctim and st_atim are
 *              the last change of any kind and the last read where kept,
 *              else st_mtim (reads are kept only if the disk is told to)
 *   st_uid, st_gid  as kept; 0 by default
 *
 * Standard input, output and error are character devices (S_IFCHR); a
 * pipe is S_IFIFO, a socket S_IFSOCK (k264-4). */

#ifndef _SYS_STAT_H
#define _SYS_STAT_H

#include <sys/types.h>
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

struct stat {
    dev_t st_dev;
    ino_t st_ino;
    nlink_t st_nlink;
    mode_t st_mode;
    uid_t st_uid;
    gid_t st_gid;
    dev_t st_rdev;
    off_t st_size;
    blksize_t st_blksize;
    blkcnt_t st_blocks;
    struct timespec st_atim;
    struct timespec st_mtim;
    struct timespec st_ctim;
};

#define st_atime st_atim.tv_sec
#define st_mtime st_mtim.tv_sec
#define st_ctime st_ctim.tv_sec

/* The kind, in the top bits of st_mode. */
#define S_IFMT 0170000
#define S_IFSOCK 0140000
#define S_IFLNK 0120000
#define S_IFREG 0100000
#define S_IFBLK 0060000
#define S_IFDIR 0040000
#define S_IFCHR 0020000
#define S_IFIFO 0010000

#define S_ISREG(m) (((m) & S_IFMT) == S_IFREG)
#define S_ISDIR(m) (((m) & S_IFMT) == S_IFDIR)
#define S_ISCHR(m) (((m) & S_IFMT) == S_IFCHR)
#define S_ISBLK(m) (((m) & S_IFMT) == S_IFBLK)
#define S_ISFIFO(m) (((m) & S_IFMT) == S_IFIFO)
#define S_ISLNK(m) (((m) & S_IFMT) == S_IFLNK)
#define S_ISSOCK(m) (((m) & S_IFMT) == S_IFSOCK)
/* Whether a stat is of a message queue, a semaphore or a shared memory
 * object (POSIX): TheTaaJ's are not files, so never. */
#define S_TYPEISMQ(s) ((void)(s), 0)
#define S_TYPEISSEM(s) ((void)(s), 0)
#define S_TYPEISSHM(s) ((void)(s), 0)

/* The permissions, in the low bits. */
#define S_ISUID 04000
#define S_ISGID 02000
#define S_ISVTX 01000
#define S_IRWXU 0700
#define S_IRUSR 0400
#define S_IWUSR 0200
#define S_IXUSR 0100
#define S_IRWXG 070
#define S_IRGRP 040
#define S_IWGRP 020
#define S_IXGRP 010
#define S_IRWXO 07
#define S_IROTH 04
#define S_IWOTH 02
#define S_IXOTH 01

int stat(const char *path, struct stat *out);
int fstat(int fd, struct stat *out);
/* lstat: a symbolic link the path ends in, as itself. */
int lstat(const char *path, struct stat *out);

/* Makes a directory, with `mode` less the umask where modes are kept. */
int mkdir(const char *path, mode_t mode);
/* A FIFO by name: TheTaaJ's file systems keep none, so -1 always:
 * EEXIST if the name is taken, ENOTDIR and the like if the path cannot
 * be, otherwise ENOSYS (unix.c). */
int mkfifo(const char *path, mode_t mode);
/* mknod: a FIFO (mode S_IFIFO, device 0) as mkfifo; anything else - a
 * device, or a file made this way - EPERM: no program may. (unix.c) */
int mknod(const char *path, mode_t mode, dev_t device);
/* The same, with path taken from the directory dirfd is open on
 * (fcntl.h's AT_ flags). */
int fstatat(int dirfd, const char *path, struct stat *out, int flags);
int mkdirat(int dirfd, const char *path, mode_t mode);
int fchmodat(int dirfd, const char *path, mode_t mode, int flags);
int mkfifoat(int dirfd, const char *path, mode_t mode);
int mknodat(int dirfd, const char *path, mode_t mode, dev_t device);

/* chmod, fchmod: the permissions, kept where the store keeps them (else
 * said yes to, and forgotten). umask (J122): the permission bits open
 * and mkdir take from the modes they are given, 022 at the start or
 * the parent's - a program started gets its starter's; returns the
 * mask before. */
/* The times: times null, or times[1].tv_nsec UTIME_NOW, marks the file
 * changed now (as touch does: a new, higher stamp too); a time given is
 * set, where times are kept; UTIME_OMIT leaves one. times[0] is the
 * time of the last read. utimensat takes path from the directory dirfd
 * is open on, as every ...at call. */
#define UTIME_NOW ((1l << 30) - 1l)
#define UTIME_OMIT ((1l << 30) - 2l)
int utimensat(int dirfd, const char *path, const struct timespec times[2], int flags);
int futimens(int fd, const struct timespec times[2]);

int chmod(const char *path, mode_t mode);
int fchmod(int fd, mode_t mode);
mode_t umask(mode_t mask);

#ifdef __cplusplus
}
#endif

#endif
