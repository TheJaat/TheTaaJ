/* xargs - a command run with the words of its input.
 *
 *   xargs [-0rtx] [-a FILE] [-E EOF] [-I REPLACE | -L LINES | -n COUNT] [-s SIZE] [COMMAND [ARG...]]
 *
 * Reads words from standard input and runs COMMAND (echo if none) with
 * its own ARGs and as many of them as fit, again until they are all
 * used. Words are split at blanks and new lines; quotes ('...', "...")
 * and a backslash keep them in one, as POSIX says. Then:
 *   -n COUNT    at most COUNT words a command
 *   -L LINES    the words of LINES lines a command (a line ending in a
 *               blank goes on to the next)
 *   -I REPLACE  a command for each line, the line (its first blanks
 *               left out) put for REPLACE in each ARG
 *   -s SIZE     a command line at most SIZE bytes
 *   -E EOF      the word EOF ends the input
 *   -x          stop if a command would not fit
 *   -t          each command, written to standard error first
 * and GNU's -0 (the words end in NUL bytes, nothing else special: for
 * `find -print0`), -r (no command at all if there are no words) and -a
 * FILE (the words from FILE, not standard input: on TheTaaJ, where only
 * a pipeline's first program can be given more by `with`, xargs can be
 * first and still read its words).
 *
 * The exit status is as POSIX and GNU have it: 0; 123 if a command
 * exited with 1 to 125; 124 if one exited with 255 (xargs stops there);
 * 125 if one was killed; 126 if one could not be run, 127 not found.
 *
 * Standard C and POSIX only: the tools check holds it to GNU's xargs
 * (TheTaaJ J91). On TheTaaJ, which has no fork, commands are started
 * with posix_spawn. */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

static int nul_ends, no_empty, trace, exact;
static const char *eof_word, *replace;
static long max_words, max_lines, max_size = 128 * 1024;
static int status;
static FILE *input; /* the words: standard input, or -a's file */

static char **fixed; /* COMMAND and its ARGs */
static int fixed_count;
static size_t fixed_size;

static void no_memory(void)
{
    fprintf(stderr, "xargs: out of memory\n");
    exit(1);
}

/* A word as read, growing. */
static char *word;
static size_t word_length, word_room;

static void add_byte(int c)
{
    if (word_length + 1 >= word_room) {
        word_room = word_room ? word_room * 2 : 64;
        if (!(word = realloc(word, word_room)))
            no_memory();
    }
    word[word_length++] = (char)c;
    word[word_length] = 0;
}

static int at_eof; /* the input, or the EOF word, has ended */

/* The next word: 1 and in `word`, or 0 at the end. `line_end` is set
 * when the word ended its line (for -L: unless the line ends in a
 * blank). With -I a whole line is the word. */
static int next_word(int *line_end)
{
    *line_end = 0;
    if (at_eof)
        return 0;
    word_length = 0;
    if (word)
        word[0] = 0;
    int c, have = 0;
    if (nul_ends) {
        while ((c = getc(input)) != EOF && c != 0) {
            add_byte(c);
            have = 1;
        }
        if (c == EOF && !have) {
            at_eof = 1;
            return 0;
        }
        *line_end = 1;
        if (!word)
            add_byte(0), word_length = 0, word[0] = 0;
        return 1;
    }
    /* Blanks before it (and, but for -I, empty lines). */
    for (;;) {
        c = getc(input);
        if (c == ' ' || c == '\t')
            continue;
        if (c == '\n')
            continue; /* an empty line has no words; with -I, no command */
        break;
    }
    if (c == EOF) {
        at_eof = 1;
        return 0;
    }
    int quote = 0, trailing_blank = 0;
    for (;; c = getc(input)) {
        if (c == EOF) {
            if (quote) {
                fprintf(stderr, "xargs: unmatched %s quote; by default quotes are special to xargs unless you use the -0 option\n",
                        quote == '\'' ? "single" : "double");
                exit(1);
            }
            at_eof = 1;
            *line_end = 1;
            break;
        }
        if (quote) {
            if (c == quote)
                quote = 0;
            else if (c == '\n') {
                fprintf(stderr, "xargs: unmatched %s quote; by default quotes are special to xargs unless you use the -0 option\n",
                        quote == '\'' ? "single" : "double");
                exit(1);
            } else
                add_byte(c);
            have = 1;
            continue;
        }
        if (c == '\n') {
            *line_end = !trailing_blank;
            break;
        }
        if ((c == ' ' || c == '\t') && !replace) {
            /* The word ends; whether the line does is in what follows. */
            int d;
            while ((d = getc(input)) == ' ' || d == '\t')
                ;
            if (d == '\n') {
                /* -L: a line ending in a blank goes on. */
                *line_end = max_lines ? 0 : 1;
            } else if (d != EOF)
                ungetc(d, input);
            else {
                at_eof = 1;
                *line_end = 1;
            }
            break;
        }
        trailing_blank = 0;
        if (c == '\'' || c == '"') {
            quote = c;
            have = 1;
            continue;
        }
        if (c == '\\') {
            c = getc(input);
            if (c == EOF)
                break;
        }
        add_byte(c);
        have = 1;
        if (replace)
            trailing_blank = 0;
    }
    if (!have && word_length == 0 && at_eof)
        return 0;
    if (!word) {
        add_byte(0);
        word_length = 0;
        word[0] = 0;
    }
    if (eof_word && strcmp(word, eof_word) == 0) {
        at_eof = 1;
        return 0;
    }
    return 1;
}

/* Runs the command; returns 0 to go on, or 1 to stop. */
static int run(char **argv)
{
    if (trace) {
        for (int i = 0; argv[i]; i++)
            fprintf(stderr, "%s%s", i ? " " : "", argv[i]);
        fputc('\n', stderr);
    }
    fflush(stdout);
    pid_t child;
    int error = posix_spawnp(&child, argv[0], NULL, NULL, argv, environ);
    if (error) {
        fprintf(stderr, "xargs: %s: %s\n", argv[0], strerror(error));
        exit(error == ENOENT ? 127 : 126);
    }
    int how;
    while (waitpid(child, &how, 0) < 0)
        if (errno != EINTR) {
            perror("xargs: waitpid");
            exit(1);
        }
    if (WIFSIGNALED(how)) {
        fprintf(stderr, "xargs: %s: terminated by signal %d\n", argv[0], WTERMSIG(how));
        exit(125);
    }
    int code = WEXITSTATUS(how);
    if (code == 255) {
        fprintf(stderr, "xargs: %s: exited with status 255; aborting\n", argv[0]);
        exit(124);
    }
    if (code)
        status = 123;
    return 0;
}

/* -I: REPLACE in each fixed word put for the line. */
static void run_replaced(const char *line)
{
    char **argv = calloc((size_t)fixed_count + 1, sizeof *argv);
    if (!argv)
        no_memory();
    size_t rl = strlen(replace), ll = strlen(line);
    for (int i = 0; i < fixed_count; i++) {
        const char *from = fixed[i];
        size_t n = 0;
        for (const char *p = strstr(from, replace); rl && p; p = strstr(p + rl, replace))
            n++;
        char *to = malloc(strlen(from) + n * ll + 1), *out = to;
        if (!to)
            no_memory();
        const char *p;
        while (rl && (p = strstr(from, replace))) {
            memcpy(out, from, (size_t)(p - from));
            out += p - from;
            memcpy(out, line, ll);
            out += ll;
            from = p + rl;
        }
        strcpy(out, from);
        argv[i] = to;
    }
    run(argv);
    for (int i = 0; i < fixed_count; i++)
        free(argv[i]);
    free(argv);
}

static long number(const char *text, char option)
{
    char *end;
    long n = strtol(text, &end, 10);
    if (*end || end == text || n < 1) {
        fprintf(stderr, "xargs: -%c %s: not a count\n", option, text);
        exit(1);
    }
    return n;
}

int main(int argc, char **argv)
{
    int option;
    static char echo[] = "echo";
    static char *just_echo[] = {echo, NULL};
    input = stdin;
    while ((option = getopt(argc, argv, "+0rtxa:E:I:L:n:s:")) != -1) {
        switch (option) {
        case '0': nul_ends = 1; break;
        case 'r': no_empty = 1; break;
        case 't': trace = 1; break;
        case 'x': exact = 1; break;
        case 'a':
            if (!(input = fopen(optarg, "r"))) {
                fprintf(stderr, "xargs: %s: %s\n", optarg, strerror(errno));
                return 1;
            }
            break;
        case 'E': eof_word = *optarg ? optarg : NULL; break;
        case 'I': replace = optarg; max_lines = 0; max_words = 0; break;
        case 'L': max_lines = number(optarg, 'L'); max_words = 0; replace = NULL; break;
        case 'n': max_words = number(optarg, 'n'); max_lines = 0; replace = NULL; break;
        case 's': max_size = number(optarg, 's'); break;
        default:
            fprintf(stderr, "usage: xargs [-0rtx] [-a FILE] [-E EOF] [-I REPLACE | -L LINES | -n COUNT] [-s SIZE] [COMMAND [ARG...]]\n");
            return 1;
        }
    }
    if (optind < argc) {
        fixed = argv + optind;
        fixed_count = argc - optind;
    } else {
        fixed = just_echo;
        fixed_count = 1;
    }
    for (int i = 0; i < fixed_count; i++)
        fixed_size += strlen(fixed[i]) + 1;
    if (fixed_size > (size_t)max_size) {
        fprintf(stderr, "xargs: the command is longer than -s %ld\n", max_size);
        return 1;
    }

    int line_end, ran = 0;
    if (replace) {
        while (next_word(&line_end)) {
            run_replaced(word);
            ran = 1;
        }
        return status;
    }

    /* The words of one command, after the fixed ones. */
    size_t room = (size_t)fixed_count + 16;
    char **command = malloc(room * sizeof *command);
    if (!command)
        no_memory();
    char *pending = NULL; /* a word that did not fit the last command */
    int pending_line_end = 0;
    for (;;) {
        int count = fixed_count, words = 0;
        long lines = 0;
        size_t size = fixed_size;
        memcpy(command, fixed, (size_t)fixed_count * sizeof *command);
        for (;;) {
            char *w;
            if (pending) {
                w = pending;
                line_end = pending_line_end;
                pending = NULL;
            } else {
                if (!next_word(&line_end))
                    break;
                if (!(w = strdup(word)))
                    no_memory();
            }
            size_t length = strlen(w) + 1;
            if (size + length > (size_t)max_size) {
                if (words == 0 || exact) {
                    fprintf(stderr, "xargs: argument line too long\n");
                    return 1;
                }
                pending = w;
                pending_line_end = line_end;
                break;
            }
            if ((size_t)count + 2 > room) {
                room *= 2;
                if (!(command = realloc(command, room * sizeof *command)))
                    no_memory();
            }
            command[count++] = w;
            size += length;
            words++;
            if (line_end)
                lines++;
            if ((max_words && words >= max_words) || (max_lines && lines >= max_lines))
                break;
        }
        if (words == 0 && (ran || no_empty))
            break;
        command[count] = NULL;
        run(command);
        ran = 1;
        for (int i = fixed_count; i < count; i++)
            free(command[i]);
        if (at_eof && !pending)
            break;
    }
    free(command);
    return status;
}
