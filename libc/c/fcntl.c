/* fcntl.c - open and fcntl, which are here and not with read and write
 * because of their three dots.
 *
 * open(path, flags) and open(path, flags, mode) are both right: the
 * third argument is given only when a file may be made. Taking "two
 * arguments or three" is something a C function can say and a Rust one
 * cannot, so these are C functions, and they call the Rust ones with
 * what matters here (libc/src/descriptors.rs). */

#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <sys/file.h>
#include <unistd.h>

int __taaj_open(const char *path, int flags);
int __taaj_openat(int dirfd, const char *path, int flags);
int __taaj_fcntl(int fd, int command, long argument);

int open(const char *path, int flags, ...)
{
    return __taaj_open(path, flags);
}

int openat(int dirfd, const char *path, int flags, ...)
{
    return __taaj_openat(dirfd, path, flags);
}

int fcntl(int fd, int command, ...)
{
    long argument = 0;
    va_list arguments;
    va_start(arguments, command);
    /* Every command here that takes a third argument takes an int, a
     * long or a pointer; a long holds any of them. */
    if (command != F_GETFD && command != F_GETFL)
        argument = va_arg(arguments, long);
    va_end(arguments);
    return __taaj_fcntl(fd, command, argument);
}

int __taaj_flock(int fd, int operation);

/* BSD's whole-file locks (sys/file.h): the file service keeps them
 * (locks-1, libc/src/descriptors.rs). */
int flock(int fd, int operation)
{
    return __taaj_flock(fd, operation);
}

/* lockf (unistd.h): fcntl's record locks from the offset on, `length`
 * bytes of them (0: to the end; negative: before the offset), as POSIX
 * says - musl's way. F_TEST is 0 if nobody else holds a lock there, or
 * -1 with EACCES. */
int lockf(int fd, int command, off_t length)
{
    struct flock lock = {.l_type = F_WRLCK, .l_whence = SEEK_CUR, .l_start = 0, .l_len = length};
    switch (command) {
    case F_TEST:
        lock.l_type = F_RDLCK;
        if (fcntl(fd, F_GETLK, &lock) < 0)
            return -1;
        if (lock.l_type == F_UNLCK)
            return 0;
        errno = EACCES;
        return -1;
    case F_ULOCK:
        lock.l_type = F_UNLCK;
        return fcntl(fd, F_SETLK, &lock);
    case F_TLOCK:
        return fcntl(fd, F_SETLK, &lock);
    case F_LOCK:
        return fcntl(fd, F_SETLKW, &lock);
    }
    errno = EINVAL;
    return -1;
}
