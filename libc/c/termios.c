/* termios.c - tcgetattr, tcsetattr and the rest of termios.h (J85),
 * on the two things the terminal does (libc/src/terminal.rs): its mode
 * - three switches, canonical, echo and signals, and since k45-tty-1
 * the special characters of c_cc - and its size. */

#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>

/* libc/src/terminal.rs. The mode's bits are abi::display::MODE_*. */
int __taaj_tty_mode(int fd, int mode);
int __taaj_tty_mode_chars(int fd, int mode, const unsigned char *chars);
int __taaj_tty_size(int fd, unsigned short *rows, unsigned short *columns);
int __taaj_tty_tostop(void);
int __taaj_tty_change(int fd);
int __taaj_tty_background(void);

#define MODE_CANONICAL 1
#define MODE_ECHO 2
#define MODE_SIGNALS 4

/* abi::display::CHARS: the special characters MODE's long form carries,
 * in its order (CHAR_INTR, CHAR_QUIT, ...). */
#define MODE_CHARS 9
/* VWERASE's place among them (abi::display::CHAR_WERASE). */
#define MODE_WERASE 6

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
    /* The special characters go with the mode (K45, k45-tty-1): the
     * terminal honours VINTR, VQUIT and VSUSP under ISIG, VERASE, VKILL,
     * VWERASE and VEOF under ICANON, a character set to _POSIX_VDISABLE
     * is off; libc's read is timed by VMIN and VTIME without ICANON. */
    unsigned char chars[MODE_CHARS] = {
        t->c_cc[VINTR], t->c_cc[VQUIT], t->c_cc[VERASE], t->c_cc[VKILL], t->c_cc[VEOF],
        t->c_cc[VSUSP], t->c_cc[VWERASE], t->c_cc[VMIN], t->c_cc[VTIME],
    };
    /* VWERASE is IEXTEN's (POSIX leaves it to the implementation, Linux
     * honours it only with IEXTEN - k45-tty-1's review): without it, no
     * key. tcgetattr still gives back what was set. */
    if (!(t->c_lflag & IEXTEN))
        chars[MODE_WERASE] = _POSIX_VDISABLE;
    if (__taaj_tty_mode_chars(fd, mode_of(t), chars) < 0)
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

/* Whether fd is a terminal: 0, or -1 and errno. */
static int terminal(int fd)
{
    return __taaj_tty_mode(fd, -1) < 0 ? -1 : 0;
}

/* tcflush, tcdrain, tcflow, tcsendbreak and tcsetpgrp: nothing to flush,
 * drain, stop or break here (see tcsetattr) - but each is one of the
 * calls POSIX stops a background job in, as tcsetattr (K45's SIGTTOU,
 * k45-2; TheJat-WSL's review, mail 449): asked first, as a change of the
 * terminal's settings - stopped until it is in front, or -1 and EIO for
 * a job whose shell has ended. Until k45-2 they asked only that fd was a
 * terminal, and a background job changed what was in front's. */
static int change(int fd)
{
    return __taaj_tty_change(fd) < 0 ? -1 : 0;
}

int tcflush(int fd, int queue)
{
    if (queue != TCIFLUSH && queue != TCOFLUSH && queue != TCIOFLUSH) {
        errno = EINVAL;
        return -1;
    }
    return change(fd);
}

int tcdrain(int fd) { return change(fd); }

/* The session the terminal is the controlling terminal of: the one this
 * program is in - it has no other terminal (and no session takes one
 * away from it here). */
pid_t tcgetsid(int fd)
{
    if (terminal(fd) < 0)
        return -1;
    return getsid(0);
}

/* A group number no process group has (k45-2): what tcgetpgrp says while
 * this program's job is behind - POSIX's "a value greater than 1 that
 * does not match the process group ID of any existing process group"
 * for a terminal whose foreground group is not one it can name. A group
 * here is a process, numbered by its pid (getpgrp), and the kernel's
 * pids count up from 1: never this high. */
#define NO_GROUP_HERE 0x7fffffff

/* The terminal's foreground group: the program's own while its job is in
 * front (the shell's word for it, K45), else one that is not it - so a
 * background less, vi or shell knows it is behind (k45-2; until then it
 * was always the program's own). */
pid_t tcgetpgrp(int fd)
{
    if (terminal(fd) < 0)
        return -1;
    return __taaj_tty_background() ? NO_GROUP_HERE : getpgrp();
}

int tcsetpgrp(int fd, pid_t group)
{
    if (change(fd) < 0)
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
    return change(fd);
}

int tcsendbreak(int fd, int duration)
{
    (void)duration;
    return change(fd);
}
