/* less.c - a pager (J48): a file a screen at a time, forward and back,
 * with a search - on termios's raw mode (J85).
 *
 *   less FILE
 *
 * Keys: Space, f, PgDn - the next screen; b, PgUp - the one before;
 * Enter, j, Down - a line on; k, Up - a line back; g, Home - the start;
 * G, End - the end; /TEXT Enter - the next line with TEXT; n, N - the
 * next, the one before; h - this list, on the status line; q, Ctrl+C -
 * done.
 *
 * TheTaaJ's terminals (term's screen, the serial console) do not move
 * the cursor by escape sequences: each screen is drawn whole, after a
 * form feed ("\f", which clears term's screen), and a long line is
 * broken by this program, a column short of the width - not left to
 * the terminal's wrapping, so it is known how many rows each line takes.
 *
 * Not on a terminal - standard output a file or a pipe, or no keys to
 * read because standard input is not the keyboard (here, keys come only
 * through standard input: there is no /dev/tty) - it copies the file
 * out whole, as `more` does when nobody is there to page. With no FILE,
 * what it reads is that copy's input. */

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <unistd.h>

/* The most bytes read: a pager keeps the whole text in memory. */
#define TEXT_MAX ((size_t)64 << 20)
/* The longest search. */
#define PATTERN_MAX 128
/* A tab's columns. */
#define TAB 8

static const char *name;
static char *text;
static size_t size;
/* Where each line starts in `text`; `lines` of them, and starts[lines]
 * is one past the last line's end (its "\n" included). */
static size_t *starts;
static size_t lines;

static unsigned rows = 24, columns = 80;
/* The first line on the screen, and the first not wholly on it. */
static size_t top, bottom;

static char pattern[PATTERN_MAX + 1];

static void fail(const char *what)
{
    fprintf(stderr, "less: %s: %s\n", what, strerror(errno));
    exit(1);
}

/* All of `fd` into `text`. */
static void read_all(int fd)
{
    size_t room = 64 * 1024;
    text = malloc(room);
    if (text == NULL)
        fail(name);
    for (;;) {
        if (size == room) {
            if (room >= TEXT_MAX) {
                fprintf(stderr, "less: %s: larger than %zu MiB\n", name, TEXT_MAX >> 20);
                exit(1);
            }
            room *= 2;
            char *more = realloc(text, room);
            if (more == NULL)
                fail(name);
            text = more;
        }
        ssize_t n = read(fd, text + size, room - size);
        if (n < 0 && errno == EINTR)
            continue;
        if (n < 0)
            fail(name);
        if (n == 0)
            break;
        size += (size_t)n;
    }
}

static void split_lines(void)
{
    size_t count = 0;
    for (size_t i = 0; i < size; i++)
        count += text[i] == '\n';
    if (size > 0 && text[size - 1] != '\n')
        count++;
    starts = malloc((count + 1) * sizeof *starts);
    if (starts == NULL)
        fail(name);
    size_t line = 0;
    starts[0] = 0;
    for (size_t i = 0; i < size; i++)
        if (text[i] == '\n')
            starts[++line] = i + 1;
    starts[count] = size;
    lines = count;
}

/* Line `i`'s bytes, without its "\n". */
static size_t line_length(size_t i)
{
    size_t end = starts[i + 1];
    if (end > starts[i] && text[end - 1] == '\n')
        end--;
    return end - starts[i];
}

/* The columns a byte takes at column `column`: a tab to the next stop,
 * a control code two ("^X"), a UTF-8 continuation byte none (its
 * character counted at its first byte), anything else one. */
static unsigned width(unsigned char byte, unsigned column)
{
    if (byte == '\t')
        return TAB - column % TAB;
    if (byte < 0x20 || byte == 0x7f)
        return 2;
    if ((byte & 0xc0) == 0x80)
        return 0;
    return 1;
}

/* The columns a row may fill: one short of the width, so the terminal
 * never wraps a row by itself. */
static unsigned row_width(void)
{
    return columns > 1 ? columns - 1 : 1;
}

/* The rows line `i` takes. */
static size_t rows_of(size_t i)
{
    const unsigned char *p = (const unsigned char *)text + starts[i];
    size_t n = line_length(i), used = 1;
    unsigned column = 0, most = row_width();
    for (size_t k = 0; k < n; k++) {
        unsigned w = width(p[k], column);
        if (column + w > most) {
            used++;
            column = 0;
            w = width(p[k], 0);
        }
        column += w;
    }
    return used;
}

/* Shows line `i`, at most `room` rows of it (the rest cut off at the
 * screen's foot); the rows shown. */
static size_t show_line(size_t i, size_t room)
{
    const unsigned char *p = (const unsigned char *)text + starts[i];
    size_t n = line_length(i), row = 0;
    unsigned column = 0, most = row_width();
    for (size_t k = 0; k < n; k++) {
        unsigned w = width(p[k], column);
        if (column + w > most) {
            putchar('\n');
            if (++row == room)
                return row;
            column = 0;
            w = width(p[k], 0);
        }
        if (p[k] == '\t') {
            for (unsigned s = 0; s < w; s++)
                putchar(' ');
        } else if (p[k] < 0x20 || p[k] == 0x7f) {
            putchar('^');
            putchar(p[k] == 0x7f ? '?' : p[k] + '@');
        } else {
            putchar(p[k]);
        }
        column += w;
    }
    putchar('\n');
    return row + 1;
}

/* The status line's text, and its length (to rub it out). */
static char status[256];
static size_t status_length;

static void set_status(const char *note)
{
    int n;
    if (lines == 0)
        n = snprintf(status, sizeof status, "less: %s: empty (END)", name);
    else if (note != NULL)
        n = snprintf(status, sizeof status, "less: %s: %s", name, note);
    else
        n = snprintf(status, sizeof status, "less: %s: lines %zu-%zu of %zu%s", name, top + 1,
                     bottom > top ? bottom : top + 1, lines, bottom >= lines ? " (END)" : "");
    status_length = n < 0 ? 0 : (size_t)n < sizeof status ? (size_t)n : sizeof status - 1;
}

/* The screen: a form feed, the lines from `top` on, the status line. */
static void draw(const char *note)
{
    size_t room = rows > 1 ? rows - 1 : 1, row = 0, i = top;
    putchar('\f');
    while (i < lines && row < room)
        row += show_line(i++, room - row);
    /* `bottom`: the first line not wholly shown - the next screen's
     * first. A line cut off at the screen's foot is shown again there. */
    bottom = top;
    for (size_t used = 0; bottom < lines && used + rows_of(bottom) <= room; bottom++)
        used += rows_of(bottom);
    if (bottom == top && top < lines)
        bottom = top + 1; /* a line longer than the screen: on, past it */
    for (; row < room; row++)
        putchar('\n');
    set_status(note);
    fputs(status, stdout);
    fflush(stdout);
}

/* The top that shows the end: as many of the last lines as fit. */
static size_t last_top(void)
{
    size_t room = rows > 1 ? rows - 1 : 1, used = 0, t = lines;
    while (t > 0 && used + rows_of(t - 1) <= room) {
        used += rows_of(t - 1);
        t--;
    }
    return t == lines && lines > 0 ? lines - 1 : t;
}

/* The top a screen back from `top`. */
static size_t page_back(void)
{
    size_t room = rows > 1 ? rows - 1 : 1, used = 0, t = top;
    while (t > 0 && used + rows_of(t - 1) <= room) {
        used += rows_of(t - 1);
        t--;
    }
    return t == top && top > 0 ? top - 1 : t;
}

static int has(size_t i, const char *what)
{
    size_t n = line_length(i), m = strlen(what);
    if (m == 0 || m > n)
        return 0;
    const char *p = text + starts[i];
    for (size_t k = 0; k + m <= n; k++)
        if (memcmp(p + k, what, m) == 0)
            return 1;
    return 0;
}

/* The next line from `from` on (or back) with the pattern; lines if none. */
static size_t find(size_t from, int forward)
{
    if (forward) {
        for (size_t i = from; i < lines; i++)
            if (has(i, pattern))
                return i;
    } else {
        for (size_t i = from; i-- > 0;)
            if (has(i, pattern))
                return i;
    }
    return lines;
}

static void search(int forward)
{
    if (pattern[0] == '\0') {
        draw("no search yet: /TEXT and Enter");
        return;
    }
    size_t at = find(forward ? top + 1 : top, forward);
    if (at == lines) {
        char note[200];
        snprintf(note, sizeof note, "\"%s\" not found %s", pattern, forward ? "below" : "above");
        draw(note);
        return;
    }
    top = at;
    draw(NULL);
}

/* Rubs the status line out: back over it, spaces, back again - all the
 * terminals here do. */
static void rub_out_status(void)
{
    for (size_t i = 0; i < status_length; i++)
        putchar('\b');
    for (size_t i = 0; i < status_length; i++)
        putchar(' ');
    for (size_t i = 0; i < status_length; i++)
        putchar('\b');
    status_length = 0;
}

/* One key's bytes (a raw read gives what one key made); 0 at the end
 * of the input. */
static ssize_t key(char *bytes, size_t room)
{
    for (;;) {
        ssize_t n = read(0, bytes, room);
        if (n < 0 && errno == EINTR)
            continue;
        return n < 0 ? 0 : n;
    }
}

/* What is typed after "/": the pattern, edited with Backspace; false
 * if it was given up (Escape, Ctrl+C, the input's end). */
static int read_pattern(void)
{
    char typed[PATTERN_MAX + 1];
    size_t length = 0;
    rub_out_status();
    putchar('/');
    fflush(stdout);
    for (;;) {
        char bytes[16];
        ssize_t n = key(bytes, sizeof bytes);
        if (n <= 0)
            return 0;
        if (n == 1 && (bytes[0] == '\n' || bytes[0] == '\r')) {
            if (length > 0) {
                memcpy(pattern, typed, length);
                pattern[length] = '\0';
            }
            return 1;
        }
        if (n == 1 && (bytes[0] == 0x1b || bytes[0] == 0x03))
            return 0;
        if (n == 1 && (bytes[0] == 0x7f || bytes[0] == 0x08)) {
            if (length == 0)
                return 0; /* Backspace past the "/": given up, as less does */
            /* A whole character: its continuation bytes, then its first. */
            while (length > 0 && ((unsigned char)typed[length - 1] & 0xc0) == 0x80)
                length--;
            if (length > 0)
                length--;
            fputs("\b \b", stdout);
            fflush(stdout);
            continue;
        }
        /* Text only: an escape (an arrow) or a control code is not. */
        if ((unsigned char)bytes[0] < 0x20 || bytes[0] == 0x7f)
            continue;
        if (length + (size_t)n > PATTERN_MAX)
            continue;
        memcpy(typed + length, bytes, (size_t)n);
        length += (size_t)n;
        fwrite(bytes, 1, (size_t)n, stdout);
        fflush(stdout);
    }
}

static int is(const char *bytes, ssize_t n, const char *what)
{
    return (size_t)n == strlen(what) && memcmp(bytes, what, (size_t)n) == 0;
}

/* Copies the text out whole: nobody to page for. */
static int copy_out(void)
{
    for (size_t done = 0; done < size;) {
        ssize_t n = write(1, text + done, size - done);
        if (n < 0 && errno == EINTR)
            continue;
        if (n <= 0)
            return 1;
        done += (size_t)n;
    }
    return 0;
}

int main(int argc, char **argv)
{
    if (argc > 2 || (argc == 2 && argv[1][0] == '-' && argv[1][1] != '\0')) {
        fprintf(stderr, "usage: less [FILE]\n");
        return 2;
    }
    int keys = isatty(0) && isatty(1);
    if (argc == 2 && strcmp(argv[1], "-") != 0) {
        name = argv[1];
        int fd = open(name, O_RDONLY);
        if (fd < 0)
            fail(name);
        read_all(fd);
        close(fd);
    } else {
        if (isatty(0)) {
            fprintf(stderr, "usage: less FILE (or: COMMAND | less)\n");
            return 2;
        }
        name = "(standard input)";
        read_all(0);
    }
    if (!keys)
        return copy_out();

    split_lines();
    struct winsize screen;
    if (ioctl(1, TIOCGWINSZ, &screen) == 0 && screen.ws_row >= 2 && screen.ws_col >= 2) {
        rows = screen.ws_row;
        columns = screen.ws_col;
    }
    struct termios before, raw;
    if (tcgetattr(0, &before) != 0)
        fail("the terminal");
    raw = before;
    /* Every key as it comes, not shown; Ctrl+C a key too - it ends this
     * as q does, the terminal put back. */
    raw.c_lflag &= ~(tcflag_t)(ICANON | ECHO | ISIG);
    if (tcsetattr(0, TCSAFLUSH, &raw) != 0)
        fail("the terminal");

    draw(NULL);
    for (;;) {
        char bytes[16];
        ssize_t n = key(bytes, sizeof bytes);
        if (n <= 0 || is(bytes, n, "q") || is(bytes, n, "Q") || is(bytes, n, "\x03"))
            break;
        if (is(bytes, n, " ") || is(bytes, n, "f") || is(bytes, n, "\x06") || is(bytes, n, "\x1b[6~")) {
            if (bottom < lines) {
                top = bottom;
                draw(NULL);
            }
        } else if (is(bytes, n, "b") || is(bytes, n, "\x02") || is(bytes, n, "\x1b[5~")) {
            if (top > 0) {
                top = page_back();
                draw(NULL);
            }
        } else if (is(bytes, n, "\n") || is(bytes, n, "\r") || is(bytes, n, "j") || is(bytes, n, "e")
                   || is(bytes, n, "\x1b[B") || is(bytes, n, "\x1bOB")) {
            if (bottom < lines) {
                top++;
                draw(NULL);
            }
        } else if (is(bytes, n, "k") || is(bytes, n, "y") || is(bytes, n, "\x1b[A") || is(bytes, n, "\x1bOA")) {
            if (top > 0) {
                top--;
                draw(NULL);
            }
        } else if (is(bytes, n, "g") || is(bytes, n, "<") || is(bytes, n, "\x1b[H") || is(bytes, n, "\x1b[1~")
                   || is(bytes, n, "\x1bOH")) {
            top = 0;
            draw(NULL);
        } else if (is(bytes, n, "G") || is(bytes, n, ">") || is(bytes, n, "\x1b[F") || is(bytes, n, "\x1b[4~")
                   || is(bytes, n, "\x1bOF")) {
            top = last_top();
            draw(NULL);
        } else if (is(bytes, n, "/")) {
            if (read_pattern())
                search(1);
            else
                draw(NULL);
        } else if (is(bytes, n, "n")) {
            search(1);
        } else if (is(bytes, n, "N")) {
            search(0);
        } else if (is(bytes, n, "h")) {
            draw("keys: Space b j k g G /TEXT n N q");
        }
    }
    tcsetattr(0, TCSANOW, &before);
    putchar('\n');
    fflush(stdout);
    return 0;
}
