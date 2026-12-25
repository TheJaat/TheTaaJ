/* termios.c - tcgetattr, tcsetattr and the rest of termios.h (J85),
 * on the two things the terminal does (libc/src/terminal.rs): its mode
 * - three switches, canonical, echo and signals - and its size. */

#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>

/* libc/src/terminal.rs. The mode's bits are abi::display::MODE_*. */
int __taaj_tty_mode(int fd, int mode);
int __taaj_tty_size(int fd, unsigned short *rows, unsigned short *columns);
int __taaj_tty_tostop(void);

#define MODE_CANONICAL 1
#define MODE_ECHO 2
#define MODE_SIGNALS 4

/* What the program last set (or the terminal as a program finds it, its
 * shell's: canonical, echo, signals), kept whole: what tcgetattr gives
 * back. One for the program - it has one terminal. */
static struct termios kept;
static int kept_set;

static void as_started(struct termios *t)
{
    memset(t, 0, sizeof *t);
    t->c_iflag = ICRNL | IXON | IUTF8;
    t->c_oflag = OPOST | ONLCR;
    t->c_cflag = CS8 | CREAD | B38400;
    t->c_lflag = ISIG | ICANON | ECHO | ECHOE | ECHOK | ECHOCTL | ECHOKE | IEXTEN;
    t->c_cc[VINTR] = 0x03;
    t->c_cc[VQUIT] = 0x1c;
    t->c_cc[VERASE] = 0x7f;
    t->c_cc[VKILL] = 0x15;
    t->c_cc[VEOF] = 0x04;
    t->c_cc[VTIME] = 0;
    t->c_cc[VMIN] = 1;
    t->c_cc[VSTART] = 0x11;
    t->c_cc[VSTOP] = 0x13;
    t->c_cc[VSUSP] = 0x1a;
    t->c_cc[VREPRINT] = 0x12;
    t->c_cc[VWERASE] = 0x17;
    t->c_cc[VLNEXT] = 0x16;
    t->c_ispeed = B38400;
    t->c_ospeed = B38400;
}

/* The terminal's mode from the three flags that it has. */
static int mode_of(const struct termios *t)
{
    return ((t->c_lflag & ICANON) ? MODE_CANONICAL : 0)
         | ((t->c_lflag & ECHO) ? MODE_ECHO : 0)
         | ((t->c_lflag & ISIG) ? MODE_SIGNALS : 0);
}

int tcgetattr(int fd, struct termios *t)
{
    if (t == NULL) {
        errno = EFAULT;
        return -1;
    }
    /* A terminal at all: ENOTTY (or EBADF) if not, with no change. */
    if (__taaj_tty_mode(fd, -1) < 0)
        return -1;
    if (!kept_set) {
        as_started(&kept);
        kept_set = 1;
    }
    *t = kept;
    /* TOSTOP is the shell's (K45, k45-k253-1): `stty tostop` at the
     * keyboard's shell, which owns the jobs and tells each of its
     * programs (abi::job_terminal's word) - read as it is now. A program
     * cannot set it for the jobs beside it: what it sets is kept in its
     * copy, and the shell's says. */
    t->c_lflag &= ~TOSTOP;
    if (__taaj_tty_tostop())
        t->c_lflag |= TOSTOP;
    return 0;
}

int tcsetattr(int fd, int when, const struct termios *t)
{
    if (t == NULL) {
        errno = EFAULT;
        return -1;
    }
    if (when != TCSANOW && when != TCSADRAIN && when != TCSAFLUSH) {
        errno = EINVAL;
        return -1;
    }
    /* TCSADRAIN, TCSAFLUSH: what was written has gone to the terminal
     * already (a write returns once it is sent), and what is typed but
     * not read is the terminal's to keep - it is not dropped. */
    if (__taaj_tty_mode(fd, mode_of(t)) < 0)
        return -1;
    kept = *t;
    kept_set = 1;
    return 0;
}

void cfmakeraw(struct termios *t)
{
    t->c_iflag &= ~(IGNBRK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON);
    t->c_oflag &= ~OPOST;
    t->c_lflag &= ~(ECHO | ECHONL | ICANON | ISIG | IEXTEN);
    t->c_cflag &= ~(CSIZE | PARENB);
    t->c_cflag |= CS8;
    t->c_cc[VMIN] = 1;
    t->c_cc[VTIME] = 0;
}

speed_t cfgetispeed(const struct termios *t) { return t->c_ispeed; }
speed_t cfgetospeed(const struct termios *t) { return t->c_ospeed; }

int cfsetispeed(struct termios *t, speed_t speed)
{
    t->c_ispeed = speed;
    return 0;
}

int cfsetospeed(struct termios *t, speed_t speed)
{
    t->c_ospeed = speed;
    return 0;
}

int cfsetspeed(struct termios *t, speed_t speed)
{
    t->c_ispeed = speed;
    t->c_ospeed = speed;
    return 0;
}

/* Each asks only that fd is a terminal: nothing to flush, drain, stop or
 * break here (see tcsetattr). */
static int terminal(int fd)
{
    return __taaj_tty_mode(fd, -1) < 0 ? -1 : 0;
}

int tcflush(int fd, int queue)
{
    if (queue != TCIFLUSH && queue != TCOFLUSH && queue != TCIOFLUSH) {
        errno = EINVAL;
        return -1;
    }
    return terminal(fd);
}

int tcdrain(int fd) { return terminal(fd); }

/* The session the terminal is the controlling terminal of: the one this
 * program is in - it has no other terminal (and no session takes one
 * away from it here). */
pid_t tcgetsid(int fd)
{
    if (terminal(fd) < 0)
        return -1;
    return getsid(0);
}

/* The terminal's foreground group: the program's own - it is taken to
 * be in the foreground, as no other group can take the terminal from
 * it (unistd.h). */
pid_t tcgetpgrp(int fd)
{
    if (terminal(fd) < 0)
        return -1;
    return getpgrp();
}

int tcsetpgrp(int fd, pid_t group)
{
    if (terminal(fd) < 0)
        return -1;
    if (group != getpgrp()) {
        errno = EPERM;
        return -1;
    }
    return 0;
}

/* The longest password getpass keeps. */
#define PASSWORD_MAX 127

/* A password, asked of the person at the keyboard: read from the
 * terminal, /dev/tty, never from standard input when that is a file or
 * another program (j65-tty-1). With no keyboard, NULL and ENXIO, as
 * musl's: it read standard input, and git's prompt (git credential,
 * started with a pipe for its input) waited on that pipe for ever. The
 * prompt goes to the screen, standard error's. */
char *getpass(const char *prompt)
{
    static char line[PASSWORD_MAX + 1];
    int tty = open("/dev/tty", O_RDONLY | O_CLOEXEC);
    if (tty < 0)
        return NULL;
    struct termios was;
    int quiet = tcgetattr(tty, &was) == 0;
    if (quiet) {
        struct termios silent = was;
        silent.c_lflag &= ~(tcflag_t)ECHO;
        quiet = tcsetattr(tty, TCSAFLUSH, &silent) == 0;
    }
    if (prompt != NULL)
        write(STDERR_FILENO, prompt, strlen(prompt));
    size_t length = 0;
    long got;
    char byte;
    while ((got = read(tty, &byte, 1)) == 1 && byte != '\n') {
        if (length < PASSWORD_MAX)
            line[length++] = byte;
    }
    line[length] = '\0';
    if (quiet) {
        tcsetattr(tty, TCSAFLUSH, &was);
        /* The new line typed was not shown. */
        write(STDERR_FILENO, "\n", 1);
    }
    close(tty);
    /* Nothing at all before the end, or a failed read: no line. */
    if (got < 0 || (got == 0 && length == 0))
        return NULL;
    return line;
}

int tcflow(int fd, int action)
{
    if (action < TCOOFF || action > TCION) {
        errno = EINVAL;
        return -1;
    }
    return terminal(fd);
}

int tcsendbreak(int fd, int duration)
{
    (void)duration;
    return terminal(fd);
}
