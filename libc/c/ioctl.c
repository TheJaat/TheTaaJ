/* ioctl.c - ioctl (sys/ioctl.h, J86): the two requests that are only
 * another way to say what fcntl does, and ENOTTY for the rest - no
 * descriptor is a terminal yet, or any other device with requests of
 * its own. */

#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stddef.h>
#include <sys/ioctl.h>

int ioctl(int fd, unsigned long request, ...)
{
    if (fcntl(fd, F_GETFD) < 0)
        return -1; /* EBADF, from fcntl */
    va_list arguments;
    va_start(arguments, request);
    void *argument = va_arg(arguments, void *);
    va_end(arguments);
    switch (request) {
    case FIONBIO: {
        if (argument == NULL) {
            errno = EFAULT;
            return -1;
        }
        int flags = fcntl(fd, F_GETFL);
        if (flags < 0)
            return -1;
        int on = *(const int *)argument;
        return fcntl(fd, F_SETFL, on ? flags | O_NONBLOCK : flags & ~O_NONBLOCK) < 0 ? -1 : 0;
    }
    case FIOCLEX:
        return fcntl(fd, F_SETFD, FD_CLOEXEC) < 0 ? -1 : 0;
    case FIONCLEX:
        return fcntl(fd, F_SETFD, 0) < 0 ? -1 : 0;
    default:
        errno = ENOTTY;
        return -1;
    }
}
