/* sort - lines in order.
 *
 *   sort [-n] [-r] [-u] [-f] [-t CHAR] [-k FIELD[,FIELD]] [FILE...]
 *
 * The lines of the files (or of standard input), in byte order - or:
 *   -n  by the number at the start of the key (a line without one is 0)
 *   -r  backwards
 *   -u  each line once (lines whose keys are equal: the first)
 *   -f  small letters as capitals
 *   -t  fields end at CHAR (else at blanks, the blanks going with the
 *       field after them, as POSIX says)
 *   -k  the key: from field FIELD to field FIELD (to the end if only
 *       one is given), counted from 1
 * Lines whose keys are equal are put in byte order of the whole line,
 * as GNU's sort does in the C locale, so the output does not depend on
 * how the lines came in. One key only: POSIX's several -k are not here.
 *
 * Standard C and POSIX only: the tools check holds it to GNU's sort in
 * the C locale (TheTaaJ J47). */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <ctype.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int numeric, reverse, unique, fold;
static int separator = -1;        /* -t's character, or -1 for blanks */
static long first_field = 0, last_field = 0; /* -k, 0: the whole line */

struct line {
    char *text;
    size_t length;
    size_t place; /* where it came in: -u keeps the first of equal keys */
};

static void no_memory(void)
{
    fprintf(stderr, "sort: out of memory\n");
    exit(2);
}

/* Where field `field` (counted from 1) of `line` starts. */
static const char *field_start(const char *text, const char *end, long field)
{
    const char *p = text;
    for (long n = 1; n < field && p < end; n++) {
        if (separator >= 0) {
            while (p < end && *p != separator)
                p++;
            if (p < end)
                p++;
        } else {
            while (p < end && isblank((unsigned char)*p))
                p++;
            while (p < end && !isblank((unsigned char)*p))
                p++;
        }
    }
    return p;
}

/* Where field `field` ends: before its separator, or before the blanks
 * of the next field. */
static const char *field_end(const char *text, const char *end, long field)
{
    const char *p = field_start(text, end, field);
    if (separator >= 0) {
        while (p < end && *p != separator)
            p++;
    } else {
        while (p < end && isblank((unsigned char)*p))
            p++;
        while (p < end && !isblank((unsigned char)*p))
            p++;
    }
    return p;
}

static void key_of(const struct line *line, const char **start, const char **end)
{
    const char *text = line->text, *stop = line->text + line->length;
    if (first_field == 0) {
        *start = text;
        *end = stop;
        return;
    }
    *start = field_start(text, stop, first_field);
    *end = last_field ? field_end(text, stop, last_field) : stop;
    if (*end < *start)
        *end = *start;
}

/* Whether the number starting at `p` (after its sign) is zero: no digit
 * other than 0, before the point or after it. */
static int is_zero(const char *p, const char *end)
{
    int point = 0;
    for (; p < end; p++) {
        if (*p == '.' && !point)
            point = 1;
        else if (!isdigit((unsigned char)*p))
            break;
        else if (*p != '0')
            return 0;
    }
    return 1;
}

/* The number at the start of a key: blanks, a sign, digits, a point and
 * more digits - compared as text of digits, so any length is exact. */
static int compare_numbers(const char *a, const char *a_end, const char *b, const char *b_end)
{
    while (a < a_end && isblank((unsigned char)*a))
        a++;
    while (b < b_end && isblank((unsigned char)*b))
        b++;
    int a_negative = a < a_end && *a == '-', b_negative = b < b_end && *b == '-';
    a += a_negative;
    b += b_negative;
    /* The digits before the point, without leading zeros. */
    const char *ai = a, *bi = b;
    while (ai < a_end && *ai == '0')
        ai++;
    while (bi < b_end && *bi == '0')
        bi++;
    const char *ae = ai, *be = bi;
    while (ae < a_end && isdigit((unsigned char)*ae))
        ae++;
    while (be < b_end && isdigit((unsigned char)*be))
        be++;
    int order = 0;
    if (ae - ai != be - bi)
        order = ae - ai < be - bi ? -1 : 1;
    else
        order = memcmp(ai, bi, (size_t)(ae - ai));
    /* Then the digits after a point, one by one, a missing one 0. */
    if (order == 0) {
        const char *af = ae < a_end && *ae == '.' ? ae + 1 : ae, *bf = be < b_end && *be == '.' ? be + 1 : be;
        int ad = af != ae, bd = bf != be;
        while (order == 0 && ((ad && af < a_end && isdigit((unsigned char)*af)) || (bd && bf < b_end && isdigit((unsigned char)*bf)))) {
            int x = ad && af < a_end && isdigit((unsigned char)*af) ? *af++ : '0';
            int y = bd && bf < b_end && isdigit((unsigned char)*bf) ? *bf++ : '0';
            order = (x > y) - (x < y);
        }
    }
    if (a_negative != b_negative) {
        /* -0 and 0 are equal; otherwise the negative one is smaller. */
        return is_zero(a, a_end) && is_zero(b, b_end) ? 0 : (a_negative ? -1 : 1);
    }
    return a_negative ? -order : order;
}

static int compare_keys(const struct line *x, const struct line *y)
{
    const char *a, *a_end, *b, *b_end;
    key_of(x, &a, &a_end);
    key_of(y, &b, &b_end);
    int order;
    if (numeric) {
        order = compare_numbers(a, a_end, b, b_end);
    } else {
        order = 0;
        while (order == 0 && a < a_end && b < b_end) {
            int c = (unsigned char)*a++, d = (unsigned char)*b++;
            if (fold) {
                c = toupper(c);
                d = toupper(d);
            }
            order = (c > d) - (c < d);
        }
        if (order == 0)
            order = (a < a_end) - (b < b_end);
    }
    return reverse ? -order : order;
}

/* Equal keys: the whole line, in byte order (backwards with -r). */
static int compare_lines(const void *p, const void *q)
{
    const struct line *x = p, *y = q;
    int order = compare_keys(x, y);
    if (order != 0)
        return order;
    if (unique)
        return (x->place > y->place) - (x->place < y->place);
    size_t n = x->length < y->length ? x->length : y->length;
    order = memcmp(x->text, y->text, n);
    if (order == 0)
        order = (x->length > y->length) - (x->length < y->length);
    return reverse ? -order : order;
}

static struct line *lines;
static size_t count, room;

static void read_lines(FILE *in)
{
    char *text = NULL;
    size_t size = 0;
    ssize_t n;
    while ((n = getline(&text, &size, in)) >= 0) {
        if (n > 0 && text[n - 1] == '\n')
            n--;
        if (count == room) {
            room = room ? room * 2 : 1024;
            struct line *bigger = realloc(lines, room * sizeof *lines);
            if (!bigger)
                no_memory();
            lines = bigger;
        }
        char *copy = malloc((size_t)n + 1);
        if (!copy)
            no_memory();
        memcpy(copy, text, (size_t)n);
        copy[n] = 0;
        lines[count] = (struct line){copy, (size_t)n, count};
        count++;
    }
    free(text);
}

static long field_number(const char *text)
{
    char *end;
    long n = strtol(text, &end, 10);
    if (n < 1 || (*end && *end != ',' && *end != '.')) {
        fprintf(stderr, "sort: -k %s: not a field\n", text);
        exit(2);
    }
    return n;
}

int main(int argc, char **argv)
{
    int option;
    while ((option = getopt(argc, argv, "nrufk:t:")) != -1) {
        switch (option) {
        case 'n': numeric = 1; break;
        case 'r': reverse = 1; break;
        case 'u': unique = 1; break;
        case 'f': fold = 1; break;
        case 't':
            if (strlen(optarg) != 1) {
                fprintf(stderr, "sort: -t needs one character\n");
                return 2;
            }
            separator = (unsigned char)optarg[0];
            break;
        case 'k': {
            first_field = field_number(optarg);
            const char *comma = strchr(optarg, ',');
            last_field = comma ? field_number(comma + 1) : 0;
            break;
        }
        default:
            fprintf(stderr, "usage: sort [-n] [-r] [-u] [-f] [-t CHAR] [-k FIELD[,FIELD]] [FILE...]\n");
            return 2;
        }
    }
    if (optind == argc)
        read_lines(stdin);
    for (int i = optind; i < argc; i++) {
        FILE *in = strcmp(argv[i], "-") == 0 ? stdin : fopen(argv[i], "r");
        if (!in) {
            fprintf(stderr, "sort: %s: %s\n", argv[i], strerror(errno));
            return 2;
        }
        read_lines(in);
        if (in != stdin)
            fclose(in);
    }
    /* Nothing read: no array at all, which qsort may not be given. */
    if (count > 1)
        qsort(lines, count, sizeof *lines, compare_lines);
    for (size_t i = 0; i < count; i++) {
        if (unique && i > 0 && compare_keys(&lines[i - 1], &lines[i]) == 0)
            continue;
        fwrite(lines[i].text, 1, lines[i].length, stdout);
        putchar('\n');
    }
    return 0;
}
