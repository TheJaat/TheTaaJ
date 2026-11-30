/* grep - the lines that match a pattern.
 *
 *   grep [-E | -F] [-c | -l | -q] [-insvx] -e PATTERN... [FILE...]
 *   grep [-E | -F] [-c | -l | -q] [-insvx] PATTERN [FILE...]
 *
 * Prints each line of the files (or of standard input) that matches a
 * pattern - with -e, any of several. As POSIX has it:
 *   -E  extended regular expressions (else basic ones)
 *   -F  fixed strings: the pattern is the text to find
 *   -i  capitals and small letters the same
 *   -v  the lines that do not match
 *   -x  the whole line must match
 *   -c  only how many lines, for each file
 *   -l  only the names of the files that have one
 *   -n  each line with its number
 *   -q  nothing: only the exit status
 *   -s  no message about a file that cannot be read
 * With more than one file, each line starts with its file's name. The
 * exit status is 0 if a line was selected, 1 if none, 2 on an error.
 *
 * Patterns are POSIX's regular expressions, from the C library
 * (regcomp, regexec: TheTaaJ's are musl's, J86). Standard C and POSIX
 * only: the tools check holds it to GNU's grep (TheTaaJ J47). */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <regex.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>

static int extended, fixed, icase, invert, whole, count_only, names_only, numbered, quiet, silent;
static char **patterns;
static size_t pattern_count;
static regex_t *compiled;

static void no_memory(void)
{
    fprintf(stderr, "grep: out of memory\n");
    exit(2);
}

static void add_pattern(const char *text)
{
    /* A pattern of several lines is several patterns, as POSIX says. */
    const char *start = text;
    for (;;) {
        const char *end = strchr(start, '\n');
        size_t length = end ? (size_t)(end - start) : strlen(start);
        char **more = realloc(patterns, (pattern_count + 1) * sizeof *patterns);
        if (!more)
            no_memory();
        patterns = more;
        if (!(patterns[pattern_count] = strndup(start, length)))
            no_memory();
        pattern_count++;
        if (!end)
            break;
        start = end + 1;
    }
}

/* Whether `line` (`length` bytes, no new line) is found by a pattern. */
static int found(const char *line, size_t length)
{
    for (size_t i = 0; i < pattern_count; i++) {
        if (fixed) {
            size_t n = strlen(patterns[i]);
            if (whole) {
                if (n == length && (icase ? strncasecmp(line, patterns[i], n) : memcmp(line, patterns[i], n)) == 0)
                    return 1;
                continue;
            }
            for (size_t at = 0; at + n <= length; at++)
                if ((icase ? strncasecmp(line + at, patterns[i], n) : memcmp(line + at, patterns[i], n)) == 0)
                    return 1;
            continue;
        }
        regmatch_t match;
        if (regexec(&compiled[i], line, 1, &match, 0) == 0) {
            if (!whole || (match.rm_so == 0 && (size_t)match.rm_eo == length))
                return 1;
        }
    }
    return 0;
}

/* Reads `in`; returns how many lines were selected. */
static long search(FILE *in, const char *name, int show_name)
{
    char *line = NULL;
    size_t size = 0;
    ssize_t n;
    long number = 0, selected = 0;
    while ((n = getline(&line, &size, in)) >= 0) {
        number++;
        if (n > 0 && line[n - 1] == '\n')
            line[--n] = 0;
        /* A line with a NUL in it is matched up to the NUL, as text. */
        if (found(line, strlen(line)) == invert)
            continue;
        selected++;
        if (quiet || names_only) {
            if (quiet)
                break;
            continue;
        }
        if (count_only)
            continue;
        if (show_name)
            printf("%s:", name);
        if (numbered)
            printf("%ld:", number);
        fwrite(line, 1, (size_t)n, stdout);
        putchar('\n');
    }
    free(line);
    if (names_only && selected)
        printf("%s\n", name);
    else if (count_only && !quiet) {
        if (show_name)
            printf("%s:", name);
        printf("%ld\n", selected);
    }
    return selected;
}

int main(int argc, char **argv)
{
    int option;
    while ((option = getopt(argc, argv, "EFcilnqsvxe:")) != -1) {
        switch (option) {
        case 'E': extended = 1; fixed = 0; break;
        case 'F': fixed = 1; extended = 0; break;
        case 'c': count_only = 1; break;
        case 'i': icase = 1; break;
        case 'l': names_only = 1; break;
        case 'n': numbered = 1; break;
        case 'q': quiet = 1; break;
        case 's': silent = 1; break;
        case 'v': invert = 1; break;
        case 'x': whole = 1; break;
        case 'e': add_pattern(optarg); break;
        default:
            fprintf(stderr, "usage: grep [-E | -F] [-c | -l | -q] [-insvx] -e PATTERN... [FILE...]\n");
            return 2;
        }
    }
    if (pattern_count == 0) {
        if (optind == argc) {
            fprintf(stderr, "usage: grep [-E | -F] [-c | -l | -q] [-insvx] PATTERN [FILE...]\n");
            return 2;
        }
        add_pattern(argv[optind++]);
    }
    if (!fixed) {
        if (!(compiled = calloc(pattern_count, sizeof *compiled)))
            no_memory();
        for (size_t i = 0; i < pattern_count; i++) {
            int error = regcomp(&compiled[i], patterns[i], (extended ? REG_EXTENDED : 0) | (icase ? REG_ICASE : 0));
            if (error) {
                char why[128];
                regerror(error, &compiled[i], why, sizeof why);
                fprintf(stderr, "grep: %s: %s\n", patterns[i], why);
                return 2;
            }
        }
    }
    int files = argc - optind, any = 0, failed = 0;
    if (files == 0)
        any = search(stdin, "(standard input)", 0) > 0;
    for (int i = optind; i < argc; i++) {
        FILE *in = strcmp(argv[i], "-") == 0 ? stdin : fopen(argv[i], "r");
        if (!in) {
            if (!silent)
                fprintf(stderr, "grep: %s: %s\n", argv[i], strerror(errno));
            failed = 1;
            continue;
        }
        if (search(in, strcmp(argv[i], "-") == 0 ? "(standard input)" : argv[i], files > 1) > 0) {
            any = 1;
            if (quiet)
                return 0;
        }
        if (in != stdin)
            fclose(in);
    }
    /* POSIX: an error is 2, unless -q found a line. */
    return failed && !(quiet && any) ? 2 : any ? 0 : 1;
}
