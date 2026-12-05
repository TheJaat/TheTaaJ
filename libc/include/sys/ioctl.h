/* sys/ioctl.h - ioctl(fd, request, ...): a device's own requests, beyond
 * read and write (J86). The numbers are Linux's, which ports compile
 * against.
 *
 * What TheTaaJ answers (libc/c/ioctl.c):
 *   FIONBIO   int *on: O_NONBLOCK on or off, as fcntl's F_SETFL (and
 *             like it, kept for a file; a pipe's ends always wait)
 *   FIOCLEX   FD_CLOEXEC on; FIONCLEX off (fcntl's F_SETFD)
 *   TCGETS, TCSETS, TCSETSW, TCSETSF   struct termios *: termios.h's
 *             tcgetattr and tcsetattr (J85)
 *   TIOCGWINSZ  struct winsize *: the terminal's rows and columns (no
 *             pixels: 0)
 * on a descriptor that is the terminal (isatty); on one that is not -
 * a file, a pipe - ENOTTY, as anywhere. Everything else fails with
 * ENOTTY: no descriptor is any other kind of device (pseudo-terminals
 * are K44). A descriptor that is not open: EBADF. */
#ifndef _SYS_IOCTL_H
#define _SYS_IOCTL_H

#ifdef __cplusplus
extern "C" {
#endif

/* A terminal's size, in characters and pixels. */
struct winsize {
    unsigned short ws_row;
    unsigned short ws_col;
    unsigned short ws_xpixel;
    unsigned short ws_ypixel;
};

#define TCGETS     0x5401
#define TCSETS     0x5402
#define TCSETSW    0x5403
#define TCSETSF    0x5404
#define TIOCSCTTY  0x540E
#define TIOCGPGRP  0x540F
#define TIOCSPGRP  0x5410
#define TIOCGWINSZ 0x5413
#define TIOCSWINSZ 0x5414
#define FIONREAD   0x541B
#define TIOCINQ    FIONREAD
#define TIOCNOTTY  0x5422
#define FIONBIO    0x5421
#define FIONCLEX   0x5450
#define FIOCLEX    0x5451

int ioctl(int fd, unsigned long request, ...);

#ifdef __cplusplus
}
#endif

#endif
