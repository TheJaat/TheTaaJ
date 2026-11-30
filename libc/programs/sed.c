/* sed - a stream editor.
 *
 *   sed [-nEs] [-i[SUFFIX]] SCRIPT [FILE...]
 *   sed [-nEs] [-i[SUFFIX]] -e SCRIPT... | -f FILE... [FILE...]
 *
 * Reads the files (or standard input) a line at a time into the pattern
 * space, runs the script on it, and prints it (unless -n). The script
 * is POSIX's:
 *   addresses   N, $, /RE/, \cREc, A1,A2, and A! for the lines not
 *               chosen; and GNU's FIRST~STEP, A1,+N and A1,~N
 *   commands    { } a i c d D g G h H l n N p P q r s t w x y = : b #
 *               and GNU's Q (quit, printing nothing), T (branch if no
 *               s replaced), and one-line a, i and c ("a text")
 *   s flags     g, N, p, w FILE, and GNU's I (any case)
 *   in the replacement: & and \1 to \9; \n; GNU's \U \L \u \l \E
 * Options: -n no printing but asked for; -e and -f the script; -E (or
 * -r) extended regular expressions; -s each file on its own (its lines
 * counted, $ its last); GNU's -i: each file edited in place (with
 * SUFFIX, the old one kept as FILE SUFFIX), which means -s.
 *
 * As GNU's: a last line without its new line is printed without it; N
 * on the last line prints the pattern space; an empty regular
 * expression is the last one used. The exit status is 0; 1 for a bad
 * script; 2 if a file could not be read; or q's or Q's.
 *
 * Standard C and POSIX only (regcomp, regexec: musl's on TheTaaJ): the
 * tools check holds it to GNU's sed (TheTaaJ J91). */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <ctype.h>
#include <errno.h>
#include <regex.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

/* ---- Memory and text ---- */

static void no_memory(void)
{
    fprintf(stderr, "sed: out of memory\n");
    exit(4);
}

static void *grow(void *p, size_t size)
{
    if (!(p = realloc(p, size ? size : 1)))
        no_memory();
    return p;
}

/* A string of bytes that grows. */
struct text {
    char *s;
    size_t length, room;
};

static void put_bytes(struct text *t, const char *s, size_t n)
{
    if (t->length + n + 1 > t->room) {
        t->room = (t->length + n + 1) * 2;
        t->s = grow(t->s, t->room);
    }
    memcpy(t->s + t->length, s, n);
    t->length += n;
    t->s[t->length] = 0;
}

static void put_byte(struct text *t, char c)
{
    put_bytes(t, &c, 1);
}

static void set_text(struct text *t, const char *s, size_t n)
{
    t->length = 0;
    put_bytes(t, s, n);
}

/* ---- Outputs ---- */

/* A file written to: standard output, or w's. `owed`: a line without its
 * new line was written last, which is given if more follows. */
struct output {
    char *name;
    FILE *file;
    int owed;
};

static struct output out_stdout, out_stderr;
static struct output **w_files;
static int w_count;
static struct output *out; /* where the pattern space goes: stdout or -i's file */

static void write_line(struct output *o, const char *s, size_t n, int newline)
{
    if (o->owed) {
        putc('\n', o->file);
        o->owed = 0;
    }
    fwrite(s, 1, n, o->file);
    if (newline)
        putc('\n', o->file);
    else
        o->owed = 1;
    if (o != out && o != &out_stdout)
        fflush(o->file);
}

static struct output *w_file(const char *name)
{
    if (strcmp(name, "/dev/stdout") == 0)
        return &out_stdout;
    if (strcmp(name, "/dev/stderr") == 0)
        return &out_stderr;
    for (int i = 0; i < w_count; i++)
        if (strcmp(w_files[i]->name, name) == 0)
            return w_files[i];
    struct output *o = grow(NULL, sizeof *o);
    o->name = strdup(name);
    o->owed = 0;
    if (!o->name)
        no_memory();
    if (!(o->file = fopen(name, "w"))) {
        fprintf(stderr, "sed: couldn't open file %s: %s\n", name, strerror(errno));
        exit(4);
    }
    w_files = grow(w_files, (size_t)(w_count + 1) * sizeof *w_files);
    w_files[w_count++] = o;
    return o;
}

/* ---- The script ---- */

enum address_kind { NONE, LINE, LAST, MATCH, STEP, PLUS, MULTIPLE };

struct address {
    enum address_kind kind;
    long n, step;
    regex_t *re; /* MATCH: NULL for the last one used */
};

/* The replacement of s: pieces of text, groups and case changes. */
enum piece_kind { LITERAL, GROUP, CASE };

struct piece {
    enum piece_kind kind;
    char *text;
    size_t length;
    int group; /* GROUP: 0 for & */
    char change; /* CASE: U, L, u, l, E */
};

struct command {
    struct address a1, a2;
    int negate;
    char name;
    int active;   /* a range: in it */
    long range_end; /* a range to a line number reached (PLUS, MULTIPLE) */
    char *text;   /* a, i, c: the text; b, t, T, :: the label; r: the file */
    int target;   /* b, t, T: the command after the label; {: after its } */
    int exit_code; /* q, Q */
    long width;   /* l */
    regex_t *re;  /* s: NULL for the last one used */
    struct piece *pieces;
    int piece_count;
    int global, nth, print, icase;
    struct output *w; /* s///w, w */
    unsigned char map[256]; /* y */
};

static struct command *commands;
static int command_count;
static int extended, quiet, separate, in_place;
static const char *suffix;

/* The script as read: all the -e and -f joined by new lines. */
static struct text script;
static size_t at;

static void bad(const char *why, ...)
{
    va_list list;
    va_start(list, why);
    fprintf(stderr, "sed: -e expression #1, char %zu: ", at);
    vfprintf(stderr, why, list);
    fputc('\n', stderr);
    va_end(list);
    exit(1);
}

static int peek(void)
{
    return at < script.length ? (unsigned char)script.s[at] : EOF;
}

static int take(void)
{
    return at < script.length ? (unsigned char)script.s[at++] : EOF;
}

static void blanks(void)
{
    while (peek() == ' ' || peek() == '\t')
        at++;
}

static long whole_number(void)
{
    long n = 0;
    while (isdigit(peek()))
        n = n * 10 + (take() - '0');
    return n;
}

/* A regular expression's text up to `delimiter`: \n made a new line,
 * \DELIMITER the delimiter, brackets read whole (the delimiter in them is
 * itself). */
static char *read_until(int delimiter, int is_regex)
{
    struct text t = {0};
    for (;;) {
        int c = take();
        if (c == EOF || (c == '\n' && is_regex))
            bad("unterminated `%c' command", is_regex == 2 ? 'y' : 's');
        if (c == delimiter)
            break;
        if (c == '\\') {
            int d = take();
            if (d == EOF)
                bad("unterminated `s' command");
            if (d == delimiter)
                put_byte(&t, (char)d);
            else if (d == 'n')
                put_byte(&t, '\n');
            else if (d == '\n' && !is_regex)
                put_byte(&t, '\n');
            else {
                put_byte(&t, '\\');
                put_byte(&t, (char)d);
            }
            continue;
        }
        if (c == '[' && is_regex == 1) {
            /* A bracket expression, whole: ] first is itself, and so are
             * [:class:], [.x.] and [=x=]. */
            put_byte(&t, '[');
            if (peek() == '^')
                put_byte(&t, (char)take());
            if (peek() == ']')
                put_byte(&t, (char)take());
            for (;;) {
                int d = take();
                if (d == EOF || d == '\n')
                    bad("unterminated address regex");
                put_byte(&t, (char)d);
                if (d == '[' && (peek() == ':' || peek() == '.' || peek() == '=')) {
                    int kind = take();
                    put_byte(&t, (char)kind);
                    while (peek() != EOF && !(script.s[at] == kind && at + 1 < script.length && script.s[at + 1] == ']'))
                        put_byte(&t, (char)take());
                    if (peek() != EOF) {
                        put_byte(&t, (char)take());
                        put_byte(&t, (char)take());
                    }
                    continue;
                }
                if (d == ']')
                    break;
            }
            continue;
        }
        put_byte(&t, (char)c);
    }
    if (!t.s)
        put_bytes(&t, "", 0);
    return t.s;
}

static regex_t *compile(const char *pattern, int icase)
{
    if (!*pattern)
        return NULL; /* the last one used */
    regex_t *re = grow(NULL, sizeof *re);
    int error = regcomp(re, pattern, (extended ? REG_EXTENDED : 0) | (icase ? REG_ICASE : 0));
    if (error) {
        char why[128];
        regerror(error, re, why, sizeof why);
        bad("%s", why);
    }
    return re;
}

static int read_address(struct address *a)
{
    int c = peek();
    if (isdigit(c)) {
        a->kind = LINE;
        a->n = whole_number();
        if (peek() == '~') {
            at++;
            a->kind = STEP;
            a->step = whole_number();
        }
        return 1;
    }
    if (c == '$') {
        at++;
        a->kind = LAST;
        return 1;
    }
    if (c == '/' || c == '\\') {
        at++;
        int delimiter = c == '/' ? '/' : take();
        if (delimiter == EOF || delimiter == '\n' || delimiter == '\\')
            bad("unexpected `,'");
        char *pattern = read_until(delimiter, 1);
        int icase = 0;
        while (peek() == 'I') {
            at++;
            icase = 1;
        }
        a->kind = MATCH;
        a->re = compile(pattern, icase);
        free(pattern);
        return 1;
    }
    return 0;
}

/* The end of a command: blanks, then ; or a new line or } or the end. */
static void end_command(void)
{
    blanks();
    int c = peek();
    if (c == ';' || c == '\n')
        at++;
    else if (c != EOF && c != '}' && c != '#')
        bad("extra characters after command");
}

/* a, i and c's text: after "a\" and a new line, lines each ended by a
 * backslash but the last; or GNU's "a text", to the end of the line. A
 * backslash keeps the next byte as it is. */
static char *read_text(void)
{
    struct text t = {0};
    blanks();
    if (peek() == '\\') {
        /* "a\": the text from the next line, or after it on this one,
         * its blanks kept, as GNU's. */
        at++;
        if (peek() == '\n')
            at++;
    }
    for (;;) {
        int c = take();
        if (c == EOF || c == '\n')
            break;
        if (c == '\\') {
            c = take();
            if (c == EOF)
                break;
        }
        put_byte(&t, (char)c);
    }
    if (!t.s)
        bad("expected \\ after `a', `c' or `i'");
    return t.s;
}

/* A label, or r and w's file: to the end of the line (labels also to a
 * ; or a blank, as GNU's). */
static char *read_word(int is_label)
{
    blanks();
    struct text t = {0};
    while (peek() != EOF && peek() != '\n' && !(is_label && (peek() == ';' || peek() == ' ' || peek() == '\t')))
        put_byte(&t, (char)take());
    if (is_label && peek() == ';')
        at++;
    if (!t.s)
        put_bytes(&t, "", 0);
    return t.s;
}

static void read_replacement(struct command *k)
{
    int delimiter = (unsigned char)script.s[at - 1];
    struct text literal = {0};
#define FLUSH()                                                                                                                                      \
    do {                                                                                                                                             \
        if (literal.length) {                                                                                                                        \
            k->pieces = grow(k->pieces, (size_t)(k->piece_count + 1) * sizeof *k->pieces);                                                           \
            k->pieces[k->piece_count++] = (struct piece){LITERAL, literal.s, literal.length, 0, 0};                                                \
            literal = (struct text){0};                                                                                                              \
        }                                                                                                                                            \
    } while (0)
    for (;;) {
        int c = take();
        if (c == EOF)
            bad("unterminated `s' command");
        if (c == delimiter)
            break;
        if (c == '&') {
            FLUSH();
            k->pieces = grow(k->pieces, (size_t)(k->piece_count + 1) * sizeof *k->pieces);
            k->pieces[k->piece_count++] = (struct piece){GROUP, NULL, 0, 0, 0};
            continue;
        }
        if (c == '\\') {
            int d = take();
            if (d == EOF)
                bad("unterminated `s' command");
            if (isdigit(d)) {
                FLUSH();
                k->pieces = grow(k->pieces, (size_t)(k->piece_count + 1) * sizeof *k->pieces);
                k->pieces[k->piece_count++] = (struct piece){GROUP, NULL, 0, d - '0', 0};
            } else if (d == 'U' || d == 'L' || d == 'u' || d == 'l' || d == 'E') {
                FLUSH();
                k->pieces = grow(k->pieces, (size_t)(k->piece_count + 1) * sizeof *k->pieces);
                k->pieces[k->piece_count++] = (struct piece){CASE, NULL, 0, 0, (char)d};
            } else if (d == 'n')
                put_byte(&literal, '\n');
            else if (d == 't')
                put_byte(&literal, '\t');
            else
                put_byte(&literal, (char)d); /* \&, \\, \DELIMITER, \ and a new line */
            continue;
        }
        put_byte(&literal, (char)c);
    }
    FLUSH();
#undef FLUSH
}

static void read_y(struct command *k)
{
    int delimiter = take();
    if (delimiter == EOF || delimiter == '\n' || delimiter == '\\')
        bad("unterminated `y' command");
    char *from = read_until(delimiter, 2), *to = read_until(delimiter, 2);
    /* \\ is a backslash; read_until left it as two. */
    struct text f = {0}, t = {0};
    for (char *s = from; *s; s++) {
        if (*s == '\\' && s[1] == '\\')
            s++;
        else if (*s == '\\')
            bad("unknown option to `y'");
        put_byte(&f, *s);
    }
    for (char *s = to; *s; s++) {
        if (*s == '\\' && s[1] == '\\')
            s++;
        else if (*s == '\\')
            bad("unknown option to `y'");
        put_byte(&t, *s);
    }
    if (f.length != t.length)
        bad("strings for `y' command are different lengths");
    for (int i = 0; i < 256; i++)
        k->map[i] = (unsigned char)i;
    for (size_t i = 0; i < f.length; i++)
        k->map[(unsigned char)f.s[i]] = (unsigned char)t.s[i];
    free(from);
    free(to);
    free(f.s);
    free(t.s);
}

static void parse(void)
{
    int *open = NULL, depth = 0;
    /* "#n" on the first line, alone, is -n. */
    if (script.length >= 2 && script.s[0] == '#' && script.s[1] == 'n' && (script.length == 2 || script.s[2] == '\n'))
        quiet = 1;
    for (;;) {
        while (peek() == ' ' || peek() == '\t' || peek() == '\n' || peek() == ';')
            at++;
        if (peek() == EOF)
            break;
        if (peek() == '#') {
            while (peek() != EOF && peek() != '\n')
                at++;
            continue;
        }
        commands = grow(commands, (size_t)(command_count + 1) * sizeof *commands);
        struct command *k = &commands[command_count];
        memset(k, 0, sizeof *k);
        if (read_address(&k->a1)) {
            blanks();
            if (peek() == ',') {
                at++;
                blanks();
                if (peek() == '+' || peek() == '~') {
                    k->a2.kind = take() == '+' ? PLUS : MULTIPLE;
                    k->a2.n = whole_number();
                } else if (!read_address(&k->a2))
                    bad("unexpected `,'");
                if (k->a2.kind == STEP)
                    k->a2.kind = LINE;
            }
        }
        blanks();
        while (peek() == '!') {
            at++;
            k->negate = 1;
            blanks();
        }
        int name = take();
        if (name == EOF)
            bad("missing command");
        k->name = (char)name;
        command_count++;
        switch (name) {
        case '{':
            open = grow(open, (size_t)(depth + 1) * sizeof *open);
            open[depth++] = command_count - 1;
            break;
        case '}':
            if (!depth)
                bad("unexpected `}'");
            if (k->a1.kind != NONE)
                bad("} doesn't want any addresses");
            commands[open[--depth]].target = command_count;
            end_command();
            break;
        case 'a': case 'i': case 'c':
            k->text = read_text();
            break;
        case ':':
            if (k->a1.kind != NONE)
                bad(": doesn't want any addresses");
            k->text = read_word(1);
            if (!*k->text)
                bad("\":\" lacks a label");
            break;
        case 'b': case 't': case 'T':
            k->text = read_word(1);
            break;
        case 'r': case 'w':
            k->text = read_word(0);
            if (!*k->text)
                bad("missing filename in r/R/w/W commands");
            if (name == 'w')
                k->w = w_file(k->text);
            break;
        case 'q': case 'Q':
            if (k->a2.kind != NONE)
                bad("command only uses one address");
            blanks();
            k->exit_code = (int)whole_number();
            end_command();
            break;
        case 'l':
            blanks();
            k->width = isdigit(peek()) ? whole_number() : 70;
            end_command();
            break;
        case '=': case 'd': case 'D': case 'g': case 'G': case 'h': case 'H': case 'n': case 'N':
        case 'p': case 'P': case 'x':
            end_command();
            break;
        case 's': {
            int delimiter = take();
            if (delimiter == EOF || delimiter == '\n' || delimiter == '\\')
                bad("unterminated `s' command");
            char *pattern = read_until(delimiter, 1);
            read_replacement(k);
            for (;;) {
                int c = peek();
                if (c == 'g') {
                    at++;
                    k->global = 1;
                } else if (c == 'p') {
                    at++;
                    k->print = 1;
                } else if (c == 'I' || c == 'i') {
                    at++;
                    k->icase = 1;
                } else if (isdigit(c)) {
                    k->nth = (int)whole_number();
                    if (!k->nth)
                        bad("number option to `s' command may not be zero");
                } else if (c == 'w') {
                    at++;
                    char *name = read_word(0);
                    k->w = w_file(name);
                    free(name);
                    break;
                } else
                    break;
            }
            if (!k->nth)
                k->nth = 1;
            k->re = compile(pattern, k->icase);
            free(pattern);
            end_command();
            break;
        }
        case 'y':
            read_y(k);
            end_command();
            break;
        default:
            bad("unknown command: `%c'", name);
        }
    }
    if (depth)
        bad("unmatched `{'");
    free(open);
    /* Labels. */
    for (int i = 0; i < command_count; i++) {
        struct command *k = &commands[i];
        if (k->name != 'b' && k->name != 't' && k->name != 'T')
            continue;
        if (!*k->text) {
            k->target = command_count;
            continue;
        }
        k->target = -1;
        for (int j = 0; j < command_count; j++)
            if (commands[j].name == ':' && strcmp(commands[j].text, k->text) == 0)
                k->target = j;
        if (k->target < 0) {
            /* GNU's says 4 for this one. */
            fprintf(stderr, "sed: can't find label for jump to `%s'\n", k->text);
            exit(4);
        }
    }
}

/* ---- Input ---- */

static char **names;
static int name_count, next_name, status;
static FILE *in;
static const char *in_name;
static char *temp_name; /* -i: the file being written */

struct line {
    struct text text;
    int newline; /* it ended in one */
};

static struct line ahead;
static int have_ahead, ahead_file_ended;
static long line_number;

static void finish_in_place(void)
{
    if (!temp_name)
        return;
    if (fclose(out->file) != 0)
        fprintf(stderr, "sed: couldn't close %s: %s\n", temp_name, strerror(errno));
    if (suffix && *suffix) {
        size_t n = strlen(in_name) + strlen(suffix) + 1;
        char *old = grow(NULL, n);
        snprintf(old, n, "%s%s", in_name, suffix);
        if (rename(in_name, old) != 0)
            fprintf(stderr, "sed: cannot rename %s: %s\n", in_name, strerror(errno));
        free(old);
    }
    if (rename(temp_name, in_name) != 0)
        fprintf(stderr, "sed: cannot rename %s: %s\n", temp_name, strerror(errno));
    free(temp_name);
    temp_name = NULL;
    free(out);
    out = &out_stdout;
}

/* Opens the next file that can be; 0 when none are left. */
static int open_next(void)
{
    if (in && in != stdin)
        fclose(in);
    in = NULL;
    while (next_name < name_count) {
        const char *name = names[next_name++];
        if (strcmp(name, "-") == 0 && !in_place) {
            in = stdin;
            in_name = "-";
            return 1;
        }
        struct stat st;
        if (stat(name, &st) == 0 && S_ISDIR(st.st_mode)) {
            fprintf(stderr, "sed: couldn't edit %s: not a regular file\n", name);
            status = in_place ? 4 : 2;
            continue;
        }
        if (!(in = fopen(name, "r"))) {
            fprintf(stderr, "sed: can't read %s: %s\n", name, strerror(errno));
            status = 2;
            continue;
        }
        in_name = name;
        return 1;
    }
    return 0;
}

/* Reads a line of the open file into `ahead`; 0 at its end. */
static int read_ahead(void)
{
    if (!in)
        return 0;
    ahead.text.length = 0;
    int c, any = 0;
    while ((c = getc(in)) != EOF && c != '\n') {
        put_byte(&ahead.text, (char)c);
        any = 1;
    }
    if (c == EOF && !any)
        return 0;
    if (!ahead.text.s)
        put_bytes(&ahead.text, "", 0);
    ahead.newline = c == '\n';
    return 1;
}

/* Looks ahead to the next line: in this file (with -s), or any. */
static void fill_ahead(void)
{
    if (have_ahead)
        return;
    if (read_ahead()) {
        have_ahead = 1;
        ahead_file_ended = 0;
        return;
    }
    ahead_file_ended = 1;
    if (separate)
        return;
    while (open_next())
        if (read_ahead()) {
            have_ahead = 1;
            return;
        }
}

static int is_last(void)
{
    fill_ahead();
    return !have_ahead;
}

/* The next line into `space`; 0 if there is none. Starts the next file
 * (and -i's output for it) when this one ends. */
/* Whether each buffer's text ended in a new line, as GNU's keeps it: x
 * swaps them, g, G, h and H take the one copied from's. */
static int current_newline, hold_newline = 1;

static int next_line(struct text *space, int append)
{
    fill_ahead();
    if (!have_ahead) {
        if (!separate)
            return 0;
        /* -s, -i: the next file. */
        for (;;) {
            if (!open_next())
                return 0;
            finish_in_place();
            line_number = 0;
            if (in_place) {
                size_t n = strlen(in_name) + 16;
                temp_name = grow(NULL, n);
                snprintf(temp_name, n, "%s.sedXXXXXX", in_name);
                int fd = mkstemp(temp_name);
                struct stat st;
                if (fd < 0) {
                    fprintf(stderr, "sed: couldn't open temporary file %s: %s\n", temp_name, strerror(errno));
                    exit(4);
                }
                if (stat(in_name, &st) == 0)
                    fchmod(fd, st.st_mode & 07777);
                out = grow(NULL, sizeof *out);
                out->name = temp_name;
                out->owed = 0;
                if (!(out->file = fdopen(fd, "w")))
                    no_memory();
            }
            if (read_ahead()) {
                have_ahead = 1;
                break;
            }
        }
    }
    if (append)
        put_byte(space, '\n');
    else
        space->length = 0;
    put_bytes(space, ahead.text.s, ahead.text.length);
    current_newline = ahead.newline;
    have_ahead = 0;
    line_number++;
    return 1;
}

/* ---- Running ---- */

static struct text space, hold;
static regex_t *last_re;
static int replaced; /* t: an s replaced since the last line read or t */

/* What is printed at the end of the cycle: a's text and r's files. */
struct append {
    char *text; /* a: the text */
    const char *file; /* r */
};
static struct append *appends;
static int append_count;

static void flush_appends(void)
{
    for (int i = 0; i < append_count; i++) {
        if (appends[i].text)
            write_line(out, appends[i].text, strlen(appends[i].text), 1);
        else {
            FILE *f = fopen(appends[i].file, "r");
            if (!f)
                continue;
            char buffer[4096];
            size_t n;
            if (out->owed) {
                putc('\n', out->file);
                out->owed = 0;
            }
            while ((n = fread(buffer, 1, sizeof buffer, f)) > 0)
                fwrite(buffer, 1, n, out->file);
            fclose(f);
        }
    }
    append_count = 0;
}

static void add_append(char *text, const char *file)
{
    appends = grow(appends, (size_t)(append_count + 1) * sizeof *appends);
    appends[append_count++] = (struct append){text, file};
}

static regex_t *regex_of(regex_t *re)
{
    if (re)
        last_re = re;
    if (!last_re) {
        fprintf(stderr, "sed: no previous regular expression\n");
        exit(1);
    }
    return last_re;
}

static int matches(regex_t *re, const char *s)
{
    return regexec(regex_of(re), s, 0, NULL, 0) == 0;
}

static int address_is(struct address *a)
{
    switch (a->kind) {
    case LINE: return line_number == a->n;
    case LAST: return is_last();
    case MATCH: return matches(a->re, space.s);
    case STEP: return a->step <= 0 ? line_number == a->n : line_number >= a->n && (line_number - a->n) % a->step == 0;
    default: return 0;
    }
}

/* Whether the command is for this line. */
static int chosen(struct command *k)
{
    int yes;
    if (k->a1.kind == NONE)
        yes = 1;
    else if (k->a2.kind == NONE)
        yes = address_is(&k->a1);
    else if (k->active) {
        /* In the range: does this line end it? */
        yes = 1;
        switch (k->a2.kind) {
        case LINE: if (line_number >= k->a2.n) k->active = 0; break;
        case PLUS: case MULTIPLE: if (line_number >= k->range_end) k->active = 0; break;
        case LAST: if (is_last()) k->active = 0; break;
        case MATCH: if (matches(k->a2.re, space.s)) k->active = 0; break;
        default: k->active = 0;
        }
    } else if (address_is(&k->a1)) {
        yes = 1;
        k->active = 1;
        switch (k->a2.kind) {
        case LINE:
            /* A second line number not after the first: this line only. */
            if (k->a2.n <= line_number)
                k->active = 0;
            break;
        case PLUS:
            k->range_end = line_number + k->a2.n;
            if (k->a2.n == 0)
                k->active = 0;
            break;
        case MULTIPLE:
            if (k->a2.n <= 0 || line_number % k->a2.n == 0)
                k->active = 0;
            else
                k->range_end = (line_number / k->a2.n + 1) * k->a2.n;
            break;
        case LAST:
            if (is_last())
                k->active = 0;
            break;
        default:
            break;
        }
    } else
        yes = 0;
    return yes != k->negate;
}

static void change_case(struct text *t, const char *s, size_t n, char *mode, char *once)
{
    for (size_t i = 0; i < n; i++) {
        int c = (unsigned char)s[i];
        if (*once) {
            c = *once == 'u' ? toupper(c) : tolower(c);
            *once = 0;
        } else if (*mode == 'U')
            c = toupper(c);
        else if (*mode == 'L')
            c = tolower(c);
        put_byte(t, (char)c);
    }
}

/* s: returns whether it replaced. */
static int substitute(struct command *k)
{
    regex_t *re = regex_of(k->re);
    regmatch_t m[10];
    struct text result = {0};
    size_t length = space.length, position = 0;
    long previous_end = -1;
    int count = 0, did = 0;
    put_bytes(&result, "", 0);
    while (position <= length) {
        if (regexec(re, space.s + position, 10, m, position ? REG_NOTBOL : 0) != 0)
            break;
        size_t start = position + (size_t)m[0].rm_so, end = position + (size_t)m[0].rm_eo;
        if (start == end && (long)start == previous_end) {
            /* An empty match just after a match is none. */
            if (start >= length)
                break;
            put_bytes(&result, space.s + position, start - position + 1);
            position = start + 1;
            continue;
        }
        count++;
        put_bytes(&result, space.s + position, start - position);
        if (count >= k->nth) {
            char mode = 0, once = 0;
            for (int i = 0; i < k->piece_count; i++) {
                struct piece *p = &k->pieces[i];
                if (p->kind == LITERAL)
                    change_case(&result, p->text, p->length, &mode, &once);
                else if (p->kind == GROUP) {
                    if (m[p->group].rm_so >= 0)
                        change_case(&result, space.s + position + m[p->group].rm_so, (size_t)(m[p->group].rm_eo - m[p->group].rm_so), &mode, &once);
                } else if (p->change == 'u' || p->change == 'l')
                    once = p->change;
                else
                    mode = p->change == 'E' ? 0 : p->change, once = 0;
            }
            did = 1;
        } else
            put_bytes(&result, space.s + start, end - start);
        previous_end = (long)end;
        if (start == end) {
            if (start < length)
                put_byte(&result, space.s[start]);
            position = start + 1;
        } else
            position = end;
        if (did && !k->global)
            break;
    }
    if (!did) {
        free(result.s);
        return 0;
    }
    if (position < length)
        put_bytes(&result, space.s + position, length - position);
    free(space.s);
    space = result;
    return 1;
}

static void list(long width)
{
    struct text t = {0};
    long column = 0;
    put_bytes(&t, "", 0);
    for (size_t i = 0; i < space.length; i++) {
        unsigned char c = (unsigned char)space.s[i];
        char o[8];
        const char *escape = NULL;
        switch (c) {
        case '\\': escape = "\\\\"; break;
        case '\a': escape = "\\a"; break;
        case '\b': escape = "\\b"; break;
        case '\f': escape = "\\f"; break;
        case '\n': escape = "\\n"; break;
        case '\r': escape = "\\r"; break;
        case '\t': escape = "\\t"; break;
        case '\v': escape = "\\v"; break;
        }
        if (escape)
            strcpy(o, escape);
        else if (isprint(c))
            o[0] = (char)c, o[1] = 0;
        else
            snprintf(o, sizeof o, "\\%03o", c);
        long n = (long)strlen(o);
        if (width > 1 && column + n > width - 1) {
            put_bytes(&t, "\\\n", 2);
            column = 0;
        }
        put_bytes(&t, o, (size_t)n);
        column += n;
    }
    put_byte(&t, '$');
    write_line(&out_stdout, t.s, t.length, 1);
    free(t.s);
}

static void print_space(struct output *o)
{
    write_line(o, space.s, space.length, current_newline || o != out);
}

/* Ends: the pattern space printed (unless -n or Q), the appends. */
static void quit(int print, int code)
{
    if (print && !quiet)
        print_space(out);
    flush_appends();
    finish_in_place();
    fflush(stdout);
    exit(code);
}

int main(int argc, char **argv)
{
    int option, have_script = 0;
    out_stdout.file = stdout;
    out_stderr.file = stderr;
    out = &out_stdout;
    while ((option = getopt(argc, argv, "nrEsi::e:f:")) != -1) {
        switch (option) {
        case 'n': quiet = 1; break;
        case 'r': case 'E': extended = 1; break;
        case 's': separate = 1; break;
        case 'i': in_place = separate = 1; suffix = optarg; break;
        case 'e':
            if (have_script)
                put_byte(&script, '\n');
            put_bytes(&script, optarg, strlen(optarg));
            have_script = 1;
            break;
        case 'f': {
            FILE *f = strcmp(optarg, "-") == 0 ? stdin : fopen(optarg, "r");
            if (!f) {
                fprintf(stderr, "sed: couldn't open file %s: %s\n", optarg, strerror(errno));
                return 1;
            }
            if (have_script)
                put_byte(&script, '\n');
            int c;
            while ((c = getc(f)) != EOF)
                put_byte(&script, (char)c);
            if (script.length && script.s[script.length - 1] == '\n')
                script.s[--script.length] = 0;
            if (f != stdin)
                fclose(f);
            have_script = 1;
            break;
        }
        default:
            fprintf(stderr, "usage: sed [-nEs] [-i[SUFFIX]] [-e SCRIPT | -f FILE]... [SCRIPT] [FILE...]\n");
            return 1;
        }
    }
    if (!have_script) {
        if (optind == argc) {
            fprintf(stderr, "usage: sed [-nEs] [-i[SUFFIX]] [-e SCRIPT | -f FILE]... [SCRIPT] [FILE...]\n");
            return 1;
        }
        put_bytes(&script, argv[optind], strlen(argv[optind]));
        optind++;
    }
    if (!script.s)
        put_bytes(&script, "", 0);
    parse();

    static char dash[] = "-";
    static char *just_stdin[] = {dash};
    if (optind < argc) {
        names = argv + optind;
        name_count = argc - optind;
    } else {
        if (in_place) {
            fprintf(stderr, "sed: no input files\n");
            return 1; /* GNU's says 1 for this too... after printing; close enough */
        }
        names = just_stdin;
        name_count = 1;
    }
    if (!separate)
        open_next();
    put_bytes(&space, "", 0);
    put_bytes(&hold, "", 0);

    int restart = 0; /* D: the cycle again, no line read */
    for (;;) {
        if (!restart) {
            if (!next_line(&space, 0))
                break;
            replaced = 0;
        }
        restart = 0;
        int pc = 0, deleted = 0;
        while (pc < command_count) {
            struct command *k = &commands[pc];
            if (k->name == '}' || k->name == ':' || k->name == '#') {
                pc++;
                continue;
            }
            if (!chosen(k)) {
                pc = k->name == '{' ? k->target : pc + 1;
                continue;
            }
            pc++;
            switch (k->name) {
            case '{': break;
            case '=': {
                char number[32];
                int n = snprintf(number, sizeof number, "%ld", line_number);
                write_line(out, number, (size_t)n, 1);
                break;
            }
            case 'a': add_append(k->text, NULL); break;
            case 'r': add_append(NULL, k->text); break;
            case 'i': write_line(out, k->text, strlen(k->text), 1); break;
            case 'c':
                /* A range: the text at its end only. */
                if (k->a2.kind == NONE || !k->active || k->negate)
                    write_line(out, k->text, strlen(k->text), 1);
                deleted = 1;
                break;
            case 'b': pc = k->target; break;
            case 't':
                if (replaced) {
                    replaced = 0;
                    pc = k->target;
                }
                break;
            case 'T':
                if (!replaced)
                    pc = k->target;
                else
                    replaced = 0;
                break;
            case 'd': deleted = 1; break;
            case 'D': {
                char *newline = memchr(space.s, '\n', space.length);
                if (!newline) {
                    deleted = 1;
                    break;
                }
                size_t cut = (size_t)(newline - space.s) + 1;
                memmove(space.s, space.s + cut, space.length - cut + 1);
                space.length -= cut;
                deleted = 1;
                restart = 1;
                break;
            }
            case 'g': set_text(&space, hold.s, hold.length); current_newline = hold_newline; break;
            case 'G':
                put_byte(&space, '\n');
                put_bytes(&space, hold.s, hold.length);
                current_newline = hold_newline;
                break;
            case 'h': set_text(&hold, space.s, space.length); hold_newline = current_newline; break;
            case 'H':
                put_byte(&hold, '\n');
                put_bytes(&hold, space.s, space.length);
                hold_newline = current_newline;
                break;
            case 'x': {
                struct text t = space;
                space = hold;
                hold = t;
                int n = current_newline;
                current_newline = hold_newline;
                hold_newline = n;
                break;
            }
            case 'l': list(k->width); break;
            case 'n':
                if (is_last() && !(separate && next_name < name_count))
                    quit(1, status);
                if (!quiet)
                    print_space(out);
                flush_appends();
                next_line(&space, 0);
                break;
            case 'N':
                if (is_last() && !(separate && next_name < name_count))
                    quit(1, status);
                flush_appends();
                next_line(&space, 1);
                break;
            case 'p': print_space(out); break;
            case 'P': {
                char *newline = memchr(space.s, '\n', space.length);
                if (newline)
                    write_line(out, space.s, (size_t)(newline - space.s), 1);
                else
                    print_space(out);
                break;
            }
            case 'q': quit(1, k->exit_code); break;
            case 'Q': quit(0, k->exit_code); break;
            case 's':
                if (substitute(k)) {
                    replaced = 1;
                    if (k->print)
                        print_space(out);
                    if (k->w)
                        print_space(k->w);
                }
                break;
            case 'w': print_space(k->w); break;
            case 'y':
                for (size_t i = 0; i < space.length; i++)
                    space.s[i] = (char)k->map[(unsigned char)space.s[i]];
                break;
            }
            if (deleted)
                break;
        }
        if (!deleted && !quiet)
            print_space(out);
        flush_appends();
    }
    finish_in_place();
    fflush(stdout);
    return status;
}
