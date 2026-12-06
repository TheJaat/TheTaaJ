/* ctty.c - termios on TheTaaJ (J85), for the boot tests: the terminal's
 * size, its mode as a program finds it, three keys read raw - Ctrl+C
 * among them, a key and not a signal there - and the mode put back.
 *
 *   ctty: a terminal: in 1 out 1 err 1
 *   ctty: size ROWS COLUMNS
 *   ctty: found: canonical echo signals
 *   ctty: raw - type 3 keys
 *   ctty: keys 61 03 09
 *   ctty: back: canonical echo signals
 */

#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <unistd.h>

static void say_mode(const char *what, const struct termios *t)
{
    printf("ctty: %s:%s%s%s\n", what,
           (t->c_lflag & ICANON) ? " canonical" : " raw",
           (t->c_lflag & ECHO) ? " echo" : "",
           (t->c_lflag & ISIG) ? " signals" : "");
}

int main(void)
{
    printf("ctty: a terminal: in %d out %d err %d\n", isatty(0), isatty(1), isatty(2));
    struct winsize size;
    if (ioctl(1, TIOCGWINSZ, &size) == 0)
        printf("ctty: size %u %u\n", size.ws_row, size.ws_col);
    else
        printf("ctty: no size: %s\n", strerror(errno));

    struct termios before;
    if (tcgetattr(0, &before) != 0) {
        printf("ctty: tcgetattr: %s\n", strerror(errno));
        return 1;
    }
    say_mode("found", &before);

    struct termios raw = before;
    cfmakeraw(&raw);
    if (tcsetattr(0, TCSAFLUSH, &raw) != 0) {
        printf("ctty: tcsetattr: %s\n", strerror(errno));
        return 1;
    }
    struct termios now;
    tcgetattr(0, &now);
    if (now.c_lflag & (ICANON | ECHO | ISIG)) {
        printf("ctty: tcgetattr did not give back what was set\n");
        tcsetattr(0, TCSANOW, &before);
        return 1;
    }
    printf("ctty: raw - type 3 keys\n");
    fflush(stdout);
    unsigned char keys[3];
    int got = 0;
    while (got < 3) {
        ssize_t n = read(0, &keys[got], 1);
        if (n <= 0)
            break;
        got++;
    }
    tcsetattr(0, TCSANOW, &before);
    printf("ctty: keys");
    for (int i = 0; i < got; i++)
        printf(" %02x", keys[i]);
    printf("\n");

    tcgetattr(0, &now);
    say_mode("back", &now);
    /* Not a terminal: a descriptor that is not open. */
    struct termios none;
    if (tcgetattr(9, &none) == 0 || errno != EBADF)
        printf("ctty: descriptor 9 taken for a terminal\n");
    return got == 3 ? 0 : 1;
}
