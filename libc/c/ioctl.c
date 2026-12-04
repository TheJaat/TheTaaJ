/* ioctl.c - ioctl (sys/ioctl.h, J86): the requests that are only
 * another way to say what fcntl does, the terminal's that termios.c
 * does (J85) - its mode, TCGETS and TCSETS*, and its size, TIOCGWINSZ -
 * and ENOTTY for the rest: no descriptor is any other device with
 * requests of its own. */

#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stddef.h>
#include <sys/ioctl.h>
#include <termios.h>

/* libc/src/terminal.rs. */
int __taaj_tty_size(int fd, unsigned short *rows, unsigned short *columns);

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
    /* The struct is termios.h's whole, as musl's tcgetattr passes it. */
    case TCGETS:
        return tcgetattr(fd, argument);
    case TCSETS:
        return tcsetattr(fd, TCSANOW, argument);
    case TCSETSW:
        return tcsetattr(fd, TCSADRAIN, argument);
    case TCSETSF:
        return tcsetattr(fd, TCSAFLUSH, argument);
    case TIOCGWINSZ: {
        if (argument == NULL) {
            errno = EFAULT;
            return -1;
        }
        unsigned short rows, columns;
        if (__taaj_tty_size(fd, &rows, &columns) < 0)
            return -1;
        struct winsize *size = argument;
        size->ws_row = rows;
        size->ws_col = columns;
        /* Characters only: a terminal here has no pixels to say. */
        size->ws_xpixel = 0;
        size->ws_ypixel = 0;
        return 0;
    }
    default:
        errno = ENOTTY;
        return -1;
    }
}
