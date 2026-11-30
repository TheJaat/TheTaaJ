/* head - the first lines of files.
 *
 *   head [-n COUNT | -c BYTES] [FILE...]
 *
 * The first COUNT lines (10 unless told otherwise) of each file, or of
 * standard input if there are none; with -c, the first BYTES bytes. Of
 * several files, each comes after a line "==> FILE <==", with an empty
 * line between them, as POSIX says.
 *
 * Standard C and POSIX's getopt, nothing of TheTaaJ's own: the same
 * file compiles on the host, and the tools check (tools/tools-check.sh)
 * holds the two to GNU's head, byte for byte (TheTaaJ J47). */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static long count_of(const char *text, const char *what)
{
    char *end;
    errno = 0;
    long n = strtol(text, &end, 10);
    if (errno || *end || end == text || n < 0) {
        fprintf(stderr, "head: %s: not a count of %s\n", text, what);
        exit(2);
    }
    return n;
}

/* Copies the first `count` lines (or bytes) of `in` to standard output. */
static void head(FILE *in, long count, int bytes)
{
    int c;
    while (count > 0 && (c = getc(in)) != EOF) {
        putchar(c);
        if (bytes || c == '\n')
            count--;
    }
}

int main(int argc, char **argv)
{
    long count = 10;
    int bytes = 0, option;
    while ((option = getopt(argc, argv, "n:c:")) != -1) {
        switch (option) {
        case 'n':
            count = count_of(optarg, "lines");
            bytes = 0;
            break;
        case 'c':
            count = count_of(optarg, "bytes");
            bytes = 1;
            break;
        default:
            fprintf(stderr, "usage: head [-n COUNT | -c BYTES] [FILE...]\n");
            return 2;
        }
    }
    if (optind == argc) {
        head(stdin, count, bytes);
        return 0;
    }
    int status = 0;
    for (int i = optind; i < argc; i++) {
        FILE *in = strcmp(argv[i], "-") == 0 ? stdin : fopen(argv[i], "r");
        if (!in) {
            fprintf(stderr, "head: %s: %s\n", argv[i], strerror(errno));
            status = 1;
            continue;
        }
        if (argc - optind > 1)
            printf("%s==> %s <==\n", i > optind ? "\n" : "", argv[i]);
        head(in, count, bytes);
        if (in != stdin)
            fclose(in);
    }
    return status;
}
