/* unistd.h - what the system itself does for a program.
 *
 * The functions are in libc.a (libc/src/lib.rs). A header only says
 * what they are called and what they take; the linker finds them. */
#ifndef _UNISTD_H
#define _UNISTD_H

#ifdef __cplusplus
extern "C" {
#endif

/* C11's _Noreturn is C++'s [[noreturn]]. */
#if defined(__cplusplus) && !defined(_Noreturn)
#define _Noreturn [[noreturn]]
#endif

#include <sys/types.h>

/* The descriptors every program starts with. */
#define STDIN_FILENO  0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2

/* A descriptor is a small number standing for something open: one of
 * the three above, or a file that open (fcntl.h) returned. Each of
 * these returns -1 when it fails, with the reason in errno (errno.h). */

/* Writes count bytes to descriptor fd, where it has got to. Returns
 * how many. */
ssize_t write(int fd, const void *buffer, size_t count);

/* Reads up to count bytes. Returns how many: fewer than asked is not
 * the end; 0 is. */
ssize_t read(int fd, void *buffer, size_t count);

/* read and write at a place in a file, without moving where the next
 * read or write starts: ESPIPE for a descriptor that is not a file. */
ssize_t pread(int fd, void *buffer, size_t count, off_t offset);
ssize_t pwrite(int fd, const void *buffer, size_t count, off_t offset);

/* Done with the descriptor: its number may be given out again. */
int close(int fd);

/* Moves where the next read or write of a file starts: offset bytes
 * from the start, from where it is now, or from the end. Returns the
 * new place, counted from the start. */
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
off_t lseek(int fd, off_t offset, int whence);

/* Removes a file. */
int unlink(const char *path);
/* unlink, or rmdir with AT_REMOVEDIR, from the directory dirfd. */
int unlinkat(int dirfd, const char *path, int flags);

/* Sleeps for at least that many microseconds (nanosleep, time.h). */
int usleep(unsigned microseconds);
/* Sleeps for that many seconds: 0, or the seconds left (rounded up) if
 * a signal's handler cut the sleep short. */
unsigned sleep(unsigned seconds);

/* The program's priority moved by `increment` (positive: less
 * important); the new one, or -1 with EPERM past its ceiling. */
int nice(int increment);

/* Names that do not start with '/' are taken from path from now on;
 * getcwd says it. For this program only. */
int chdir(const char *path);
/* chdir to what fd, opened with O_DIRECTORY, is open on. */
int fchdir(int fd);

/* The file becomes length bytes long: cut short, or with zeros added. */
int truncate(const char *path, off_t length);
int ftruncate(int fd, off_t length);

/* Links: a file may have more than one name (TaajFS version 9, J109; not
 * on /tmp or a FAT volume, where link fails with EPERM, nor for a
 * directory), and there are symbolic links (TaajFS version 8, J77; not
 * on /tmp, where symlink fails with EPERM). readlink gives EINVAL ("not
 * a link") for anything else that is there. linkat takes no flags. */
int link(const char *from, const char *to);
int linkat(int fromfd, const char *from, int tofd, const char *to, int flags);
int symlink(const char *target, const char *path);
int symlinkat(const char *target, int dirfd, const char *path);
ssize_t readlink(const char *path, char *buffer, size_t size);
ssize_t readlinkat(int dirfd, const char *path, char *buffer, size_t size);

/* Owners and groups (TaajFS version 8, J76): kept, not yet enforced -
 * that waits for users. A store with none (/tmp) says yes and forgets.
 * lchown of a symbolic link sets the link's own. */
int chown(const char *path, uid_t owner, gid_t group);
int lchown(const char *path, uid_t owner, gid_t group);
int fchownat(int dirfd, const char *path, uid_t owner, gid_t group, int flags);
int fchown(int fd, uid_t owner, gid_t group);

/* Removes an empty directory. */
int rmdir(const char *path);

/* May the program use what is at path so? F_OK: it is there; R_OK,
 * X_OK: it is there (a program given the files may read them all);
 * W_OK: and this program may change files. 0, or -1 with errno. */
#define F_OK 0
#define X_OK 1
#define W_OK 2
#define R_OK 4
int access(const char *path, int mode);
int faccessat(int dirfd, const char *path, int mode, int flags);

/* 1 if the descriptor is the screen; 0 if it is a file or another
 * program (errno ENOTTY), or not open at all (EBADF). */
int isatty(int fd);

/* The terminal's name: /dev/tty, the one name it has here (cmake-2,
 * libuv). Not a terminal: NULL (ttyname) or ENOTTY (ttyname_r); ERANGE
 * if `size` is too small. */
char *ttyname(int fd);
int ttyname_r(int fd, char *name, size_t size);

/* Ends the program at once. */
_Noreturn void _exit(int code);

/* The directory the program was started in, as a path from the root,
 * into buffer (size bytes) - or, for NULL, into memory from malloc.
 * NULL, with errno ERANGE, if it does not fit. */
char *getcwd(char *buffer, size_t size);

/* The kernel's number for this process. */
pid_t getpid(void);
/* At most 256 random bytes from the kernel (sys/random.h has getrandom). */
int getentropy(void *buffer, size_t length);

/* Facts about the system: sysconf(_SC_PAGESIZE) is the size of a page
 * of memory (4096 here), _SC_NPROCESSORS_ONLN how many processors the
 * program can use (1: a program has one thread), _SC_CLK_TCK the
 * ticks of the clock in a second. -1, with EINVAL, for anything else.
 * The numbers are Linux's. */
#define _SC_ARG_MAX 0
#define _SC_CLK_TCK 2
#define _SC_OPEN_MAX 4
#define _SC_PAGESIZE 30
#define _SC_PAGE_SIZE _SC_PAGESIZE
#define _SC_NPROCESSORS_CONF 83
#define _SC_NPROCESSORS_ONLN 84
#define _SC_GETPW_R_SIZE_MAX 70
#define _SC_HOST_NAME_MAX 180
#define HOST_NAME_MAX 64
/* The room ttyname_r needs, its zero too (python-tty-1: CPython's
 * os.ttyname asks it whenever ttyname_r is there). */
#define _SC_TTY_NAME_MAX 72
#define TTY_NAME_MAX 32
/* The most buffers readv and writev take (sys/uio.h's IOV_MAX, 1024):
 * CPython's asyncio asks it when it is imported (k264-1). */
#define _SC_IOV_MAX 60
/* Symbolic links followed in one path (limits.h's SYMLOOP_MAX, 40). */
#define _SC_SYMLOOP_MAX 173

/* The least room for a program's arguments POSIX lets a system give. */
#define _POSIX_ARG_MAX 4096
/* POSIX's threads (pthread.h) are here: POSIX 2008's value, as glibc's.
 * Programs that ask whether there are threads ask this. */
#define _POSIX_THREADS 200809L
/* The c_cc value meaning "this terminal key is turned off" (termios.h):
 * '\0', Linux's and glibc's, which ports compile against, and what
 * pathconf(_PC_VDISABLE) answers. TheTaaJ's terminal keeps c_cc but
 * does not read it (termios.h): its keys are fixed - Ctrl+C a signal
 * only while ISIG is on - so a key set to this, as any other c_cc
 * change, changes nothing yet. */
#define _POSIX_VDISABLE '\0'
long sysconf(int name);

/* A file system's limits (J40): the same on every one TheTaaJ has -
 * limits.h's PATH_MAX and NAME_MAX, one name a file (no links), names
 * too long refused (NO_TRUNC). -1 with EINVAL for anything else. The
 * numbers are Linux's. */
#define _PC_LINK_MAX 0
#define _PC_MAX_CANON 1
#define _PC_MAX_INPUT 2
#define _PC_NAME_MAX 3
#define _PC_PATH_MAX 4
#define _PC_PIPE_BUF 5
#define _PC_CHOWN_RESTRICTED 6
#define _PC_NO_TRUNC 7
#define _PC_VDISABLE 8
long pathconf(const char *path, int name);
long fpathconf(int fd, int name);
int getpagesize(void);

/* SIGALRM in `seconds` (to the tick, 10 ms), in place of any alarm set
 * before; 0 only cancels. Returns the seconds the one before had left,
 * or 0. */
unsigned alarm(unsigned seconds);
/* Waits until a signal handler has run; always -1 with EINTR. */
int pause(void);

/* Replaces the program with another. TheTaaJ starts programs as new
 * processes and never replaces one: this always fails (ENOSYS). */
/* The exec family. TheTaaJ cannot replace a running program, so these
 * start the new one as a process of its own - with the arguments, the
 * environment, the current directory and every descriptor not marked
 * close-on-exec - wait for it, and end this one with its exact exit
 * code (libc/src/spawn.rs). They return only if it could not be
 * started: -1 with errno. The p forms look a name with no '/' up in
 * PATH (or, without one, in / and then /bin). */
int execvp(const char *file, char *const argv[]);
int execvpe(const char *file, char *const argv[], char *const environment[]);
int execv(const char *path, char *const argv[]);
int execve(const char *path, char *const argv[], char *const environment[]);
int execl(const char *path, const char *argument, ...);
int execlp(const char *file, const char *argument, ...);
int execle(const char *path, const char *argument, ...);

/* lockf: fcntl's record locks (fcntl.h) from the descriptor's offset,
 * `length` bytes (0: to the end) - F_LOCK waits, F_TLOCK does not
 * (EAGAIN), F_ULOCK lets go, F_TEST asks (EACCES if another holds one).
 * Held by the open file, as fcntl's are here. */
#define F_ULOCK 0
#define F_LOCK 1
#define F_TLOCK 2
#define F_TEST 3
int lockf(int fd, int command, off_t length);

/* Copies the running program: not how TheTaaJ starts programs (a new
 * one is started from its file: posix_spawn, in spawn.h): always -1,
 * ENOSYS. */
pid_t fork(void);

/* The environment, "NAME=value" strings ending in NULL: what the
 * program that started it passed (spawn.h), and what it sets itself
 * (stdlib.h). */
extern char **environ;

/* The options in argv, one letter per call (POSIX): it stops at the
 * first word that is not an option, or "--", and never reorders. A
 * leading ':' in optstring: a missing argument is ':', and nothing is
 * printed; a leading '+' is skipped. optind = 0 starts again. */
extern char *optarg;
extern int optind, opterr, optopt;
int getopt(int argc, char *const argv[], const char *optstring);

/* The session a process is in: there are no sessions, so each process
 * is its own, and the answer is its number. */
pid_t getsid(pid_t process);
/* setsid: the caller as a session of its own - which on TheTaaJ every
 * process is: its number. */
pid_t setsid(void);

/* The user and group the program runs as: there are no users (pwd.h),
 * so always 0. */
uid_t getuid(void);
uid_t geteuid(void);
gid_t getgid(void);
gid_t getegid(void);
/* Becoming the user or group 0, which every program is: 0; any other:
 * EPERM. */
int setuid(uid_t uid);
int setgid(gid_t gid);
/* A new session, a process group: each process is its own already, so
 * setsid gives its number and setpgid succeeds only for itself. */
pid_t setsid(void);
int setpgid(pid_t process, pid_t group);
/* The process group a process is in: its own number (each is its own
 * group). getpgid(0) and getpgrp() are the caller's. */
pid_t getpgid(pid_t process);
pid_t getpgrp(void);
/* The parent process: TheTaaJ does not tell a process which program
 * started it, so 0 - as Linux says of a parent outside the caller's
 * view. */
pid_t getppid(void);
/* The terminal's foreground group: the caller's own, if `fd` is a
 * terminal (the program is taken to be in the foreground: no other
 * group can take the terminal from it); -1 with ENOTTY or EBADF if
 * not. tcsetpgrp succeeds for the caller's own group only (EPERM). */
pid_t tcgetpgrp(int fd);
int tcsetpgrp(int fd, pid_t group);
/* Asks for a password: `prompt` on standard error, then a line read
 * from standard input with echo off if it is a terminal (TheTaaJ has no
 * /dev/tty). The line without its new line, at most 127 bytes (the rest
 * of a longer line is read and dropped), in a buffer the next call
 * reuses; NULL if nothing could be read. Obsolete in POSIX, but asked
 * for by programs that prompt (git's credentials). */
char *getpass(const char *prompt);
/* Not here: a program's files are its namespace's (taaj.h). ENOSYS. */
int chroot(const char *path);
/* The supplementary groups: none here (users and groups: K108). Setting
 * none succeeds; any group is refused (EPERM). */
int setgroups(size_t count, const gid_t *groups);

/* The machine's name: "taaj". */
int gethostname(char *name, size_t size);

/* A second descriptor for what fd is open on: the lowest free number
 * (dup), or `to`, closing what was there first (dup2). A file's copy
 * has its own place in the file - unlike Unix, where the two share
 * one - since the place is kept per descriptor here (fcntl.h). */
int dup(int fd);
int dup2(int fd, int to);

/* A pipe: fds[0] reads what fds[1] writes, in this program or - given
 * to one it starts (posix_spawn_file_actions_adddup2, spawn.h) - in
 * another. The reader sees the end once every write end is closed, in
 * every program that has one; a write with no reader left fails with
 * EPIPE. pipe2's O_CLOEXEC keeps both ends from the programs this one
 * starts (spawn.h); its O_NONBLOCK means nothing here - the ends wait. */
int pipe(int fds[2]);
int pipe2(int fds[2], int flags);

/* Writing out to the disk (write-batch-1): the file service holds a
 * plain write for up to 50 ms before it is on the disk, so a power cut
 * in that time loses it. fsync and fdatasync wait until what was written
 * to the file is on it (and everything else the service held with it);
 * syncfs does so for the file service that holds the file; sync for
 * everything written, by any program. */
int fsync(int fd);
int fdatasync(int fd);
int syncfs(int fd);
void sync(void);

/* crypt (XSI): a password's one-way hash, crypt.h says how; encrypt:
 * 64 bits (one a char, 0 or 1) enciphered - or, with `decrypt` not 0,
 * deciphered - in place with DES and setkey's key (stdlib.h). musl's
 * (libc/c/musl/crypt*.c, encrypt.c). */
char *crypt(const char *key, const char *setting);
/* encrypt only when asked for (_XOPEN_SOURCE, as glibc): a name many
 * programs give a function of their own. With setkey (stdlib.h) and
 * getdate (time.h), the only names this library hides behind a
 * feature-test macro (libc-conf-1). */
#if defined(_XOPEN_SOURCE) || defined(_GNU_SOURCE)
void encrypt(char block[64], int decrypt);
#endif

#ifdef __cplusplus
}
#endif

#endif
