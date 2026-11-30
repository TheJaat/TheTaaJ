/* tail - the last lines of a file.
 *
 *   tail [-n [+]COUNT | -c [+]BYTES] [FILE]
 *
 * The last COUNT lines (10 unless told otherwise) of the file, or of
 * standard input; with -c, bytes. A count with a + is where to start
 * instead, counted from 1: `tail -n +2` is everything after the first
 * line. As POSIX has it: one file (GNU's several are not here).
 *
 * The input is read whole into memory - a pipe cannot be read from its
 * end, and a file on TheTaaJ is read as fast forwards - then the end
 * found in it. Standard C and POSIX only: the tools check holds it to
 * GNU's tail (TheTaaJ J47). */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static char *whole(FILE *in, size_t *length)
{
    size_t room = 4096, used = 0;
    char *text = malloc(room);
    size_t n;
    while (text && (n = fread(text + used, 1, room - used, in)) > 0) {
        used += n;
        if (used == room) {
            char *bigger = realloc(text, room *= 2);
            if (!bigger)
                free(text);
            text = bigger;
        }
    }
    if (!text) {
        fprintf(stderr, "tail: out of memory\n");
        exit(2);
    }
    *length = used;
    return text;
}

int main(int argc, char **argv)
{
    const char *count_text = "10";
    int bytes = 0, option;
    while ((option = getopt(argc, argv, "n:c:")) != -1) {
        if (option == 'n' || option == 'c') {
            count_text = optarg;
            bytes = option == 'c';
        } else {
            fprintf(stderr, "usage: tail [-n [+]COUNT | -c [+]BYTES] [FILE]\n");
            return 2;
        }
    }
    int from_start = count_text[0] == '+';
    char *end;
    errno = 0;
    long count = strtol(count_text + (from_start || count_text[0] == '-'), &end, 10);
    if (errno || *end || count < 0) {
        fprintf(stderr, "tail: %s: not a count\n", count_text);
        return 2;
    }
    FILE *in = stdin;
    if (optind < argc && strcmp(argv[optind], "-") != 0 && !(in = fopen(argv[optind], "r"))) {
        fprintf(stderr, "tail: %s: %s\n", argv[optind], strerror(errno));
        return 1;
    }
    size_t length;
    char *text = whole(in, &length);
    size_t start;
    if (bytes) {
        if (from_start) {
            /* From byte `count`, counted from 1 (+0 is +1, as GNU has it). */
            start = count > 0 ? (size_t)count - 1 : 0;
            if (start > length)
                start = length;
        } else
            start = (size_t)count < length ? length - (size_t)count : 0;
    } else if (from_start) {
        /* After count - 1 new lines. */
        start = 0;
        for (long seen = 1; seen < count && start < length; start++)
            if (text[start] == '\n')
                seen++;
    } else {
        /* Back from the end, past `count` new lines - the last line's
         * own, if it has one, not counted. */
        start = length;
        long seen = 0;
        size_t i = length;
        if (i > 0 && text[i - 1] == '\n')
            i--;
        while (i > 0) {
            if (text[i - 1] == '\n' && ++seen == count)
                break;
            i--;
        }
        start = count == 0 ? length : i;
    }
    fwrite(text + start, 1, length - start, stdout);
    free(text);
    return 0;
}
