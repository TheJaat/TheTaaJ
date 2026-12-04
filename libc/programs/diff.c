/* diff - how two files differ, line by line.
 *
 *   diff [-u] FILE1 FILE2
 *
 * The fewest lines to remove from FILE1 and add to make FILE2, found by
 * Myers' algorithm ("An O(ND) Difference Algorithm", 1986 - GNU diff's
 * too): every way through the two files is a path, a line taken from
 * both a step along the diagonal, and the shortest path with the fewest
 * steps off it is the shortest edit. It costs time and memory in the
 * size of the files times how many lines differ, so files that are
 * nearly the same are fast however long.
 *
 * Printed as POSIX's default ("3c3", "< old", "---", "> new"), or with
 * -u as a unified diff: hunks of the changes with three lines around
 * them, which `patch` reads. A file whose last line has no new line
 * says so ("\ No newline at end of file"). "-" is standard input. The
 * exit status is 0 if the files are the same, 1 if they differ, 2 on
 * trouble.
 *
 * Standard C and POSIX only. Two shortest edits can differ, and GNU's
 * picks one by heuristics of its own: the tools check holds this one to
 * the same length as GNU's, and to `patch` making FILE2 of FILE1 with it
 * (TheTaaJ J47). */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>

struct file {
    const char *name;
    char **lines;
    size_t *lengths; /* each line's bytes, its new line not counted */
    long count;
    int last_complete; /* the last line ends in a new line */
};

static void no_memory(void)
{
    fprintf(stderr, "diff: out of memory\n");
    exit(2);
}

static int load(struct file *f, const char *name)
{
    f->name = name;
    FILE *in = strcmp(name, "-") == 0 ? stdin : fopen(name, "r");
    if (!in) {
        fprintf(stderr, "diff: %s: %s\n", name, strerror(errno));
        return -1;
    }
    char *line = NULL;
    size_t size = 0, room = 0;
    ssize_t n;
    f->last_complete = 1;
    while ((n = getline(&line, &size, in)) >= 0) {
        if ((size_t)f->count == room) {
            room = room ? room * 2 : 256;
            char **lines = realloc(f->lines, room * sizeof *lines);
            size_t *lengths = realloc(f->lengths, room * sizeof *lengths);
            if (!lines || !lengths)
                no_memory();
            f->lines = lines;
            f->lengths = lengths;
        }
        f->last_complete = n > 0 && line[n - 1] == '\n';
        size_t length = (size_t)n - (size_t)f->last_complete;
        char *copy = malloc(length + 1);
        if (!copy)
            no_memory();
        memcpy(copy, line, length);
        copy[length] = 0;
        f->lines[f->count] = copy;
        f->lengths[f->count] = length;
        f->count++;
    }
    free(line);
    if (in != stdin)
        fclose(in);
    return 0;
}

static int same_line(const struct file *a, long i, const struct file *b, long j)
{
    return a->lengths[i] == b->lengths[j] && memcmp(a->lines[i], b->lines[j], a->lengths[i]) == 0;
}

/* The edit: for each line of each file, whether it is kept. */
static char *kept_a, *kept_b;

/* Myers: the furthest each diagonal k = x - y reaches with d steps off
 * the diagonals, kept for every d, then walked back from the end. */
static void shortest_edit(const struct file *a, const struct file *b)
{
    long n = a->count, m = b->count, max = n + m;
    long offset = max + 1;
    size_t width = (size_t)(2 * max + 3);
    long *v = calloc(width, sizeof *v);
    long **trace = calloc((size_t)max + 1, sizeof *trace);
    if (!v || !trace)
        no_memory();
    long d_found = 0;
    for (long d = 0; d <= max; d++) {
        for (long k = -d; k <= d; k += 2) {
            long x = (k == -d || (k != d && v[offset + k - 1] < v[offset + k + 1])) ? v[offset + k + 1] : v[offset + k - 1] + 1;
            long y = x - k;
            while (x < n && y < m && same_line(a, x, b, y)) {
                x++;
                y++;
            }
            v[offset + k] = x;
            if (x >= n && y >= m) {
                d_found = d;
                goto done;
            }
        }
        if (!(trace[d] = malloc(width * sizeof *v)))
            no_memory();
        memcpy(trace[d], v, width * sizeof *v);
    }
done:
    if (!(trace[d_found] = malloc(width * sizeof *v)))
        no_memory();
    memcpy(trace[d_found], v, width * sizeof *v);
    kept_a = calloc((size_t)n + 1, 1);
    kept_b = calloc((size_t)m + 1, 1);
    if (!kept_a || !kept_b)
        no_memory();
    /* Back from the end: each step d came from step d - 1 on a
     * neighbouring diagonal, then slid along this one. */
    long x = n, y = m;
    for (long d = d_found; d > 0; d--) {
        long *before = trace[d - 1];
        long k = x - y;
        long previous_k = (k == -d || (k != d && before[offset + k - 1] < before[offset + k + 1])) ? k + 1 : k - 1;
        long previous_x = before[offset + previous_k], previous_y = previous_x - previous_k;
        while (x > previous_x && y > previous_y) {
            kept_a[--x] = 1;
            kept_b[--y] = 1;
        }
        /* The step off the diagonal: a line of b added, or of a removed. */
        if (x == previous_x)
            y--;
        else
            x--;
    }
    while (x > 0 && y > 0) {
        kept_a[--x] = 1;
        kept_b[--y] = 1;
    }
    for (long d = 0; d <= d_found; d++)
        free(trace[d]);
    free(trace);
    free(v);
}

/* One line, after its mark, and the note if it is the last and has no
 * new line. `unified`: "+x" ; else "> x". */
static void put(const char *mark, const struct file *f, long i)
{
    fputs(mark, stdout);
    fwrite(f->lines[i], 1, f->lengths[i], stdout);
    putchar('\n');
    if (i == f->count - 1 && !f->last_complete)
        puts("\\ No newline at end of file");
}

/* A range in POSIX's default form: "3", or "3,5". */
static void range(long first, long last)
{
    if (first == last)
        printf("%ld", first);
    else
        printf("%ld,%ld", first, last);
}

static void normal(const struct file *a, const struct file *b)
{
    long i = 0, j = 0;
    while (i < a->count || j < b->count) {
        if (i < a->count && j < b->count && kept_a[i] && kept_b[j]) {
            i++;
            j++;
            continue;
        }
        long i0 = i, j0 = j;
        while (i < a->count && !kept_a[i])
            i++;
        while (j < b->count && !kept_b[j])
            j++;
        if (i > i0 && j > j0) {
            range(i0 + 1, i);
            putchar('c');
            range(j0 + 1, j);
        } else if (i > i0) {
            range(i0 + 1, i);
            printf("d%ld", j0);
        } else {
            printf("%lda", i0);
            range(j0 + 1, j);
        }
        putchar('\n');
        for (long k = i0; k < i; k++)
            put("< ", a, k);
        if (i > i0 && j > j0)
            puts("---");
        for (long k = j0; k < j; k++)
            put("> ", b, k);
    }
}

static void header(const char *mark, const struct file *f)
{
    struct stat st;
    char when[64] = "";
    if (strcmp(f->name, "-") != 0 && stat(f->name, &st) == 0) {
        struct tm tm;
        if (gmtime_r(&st.st_mtim.tv_sec, &tm))
            snprintf(when, sizeof when, "\t%04d-%02d-%02d %02d:%02d:%02d.%09ld +0000", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour,
                     tm.tm_min, tm.tm_sec, (long)st.st_mtim.tv_nsec);
    }
    printf("%s %s%s\n", mark, f->name, when);
}

/* A unified range: "start,count", the start of an empty one being the
 * line before it, as `patch` reads it. */
static void unified_range(long start, long count)
{
    if (count == 1)
        printf("%ld", start + 1);
    else
        printf("%ld,%ld", count == 0 ? start : start + 1, count);
}

static void unified(const struct file *a, const struct file *b)
{
    enum { CONTEXT = 3 };
    header("---", a);
    header("+++", b);
    long i = 0, j = 0;
    while (i < a->count || j < b->count) {
        /* The next change. */
        while (i < a->count && j < b->count && kept_a[i] && kept_b[j]) {
            i++;
            j++;
        }
        if (i >= a->count && j >= b->count)
            break;
        /* The hunk: from CONTEXT lines before it, through every change
         * with fewer than 2 * CONTEXT + 1 kept lines between, to CONTEXT
         * after the last. */
        long start_a = i - CONTEXT < 0 ? 0 : i - CONTEXT;
        long start_b = j - (i - start_a);
        long end_a = i, end_b = j;
        for (;;) {
            while (end_a < a->count && !kept_a[end_a])
                end_a++;
            while (end_b < b->count && !kept_b[end_b])
                end_b++;
            /* Kept lines after it: as many as there are, up to the end. */
            long run = 0;
            while (end_a + run < a->count && end_b + run < b->count && kept_a[end_a + run] && kept_b[end_b + run])
                run++;
            int more = (end_a + run < a->count) || (end_b + run < b->count);
            if (more && run <= 2 * CONTEXT) {
                end_a += run;
                end_b += run;
                continue;
            }
            long after = run < CONTEXT ? run : CONTEXT;
            end_a += after;
            end_b += after;
            break;
        }
        printf("@@ -");
        unified_range(start_a, end_a - start_a);
        printf(" +");
        unified_range(start_b, end_b - start_b);
        printf(" @@\n");
        long x = start_a, y = start_b;
        while (x < end_a || y < end_b) {
            if (x < end_a && y < end_b && kept_a[x] && kept_b[y]) {
                put(" ", a, x++);
                y++;
                continue;
            }
            while (x < end_a && !kept_a[x])
                put("-", a, x++);
            while (y < end_b && !kept_b[y])
                put("+", b, y++);
        }
        i = end_a;
        j = end_b;
    }
}

int main(int argc, char **argv)
{
    int uni = 0, first = 1;
    if (argc > 1 && strcmp(argv[1], "-u") == 0) {
        uni = 1;
        first = 2;
    }
    if (argc - first != 2) {
        fprintf(stderr, "usage: diff [-u] FILE1 FILE2\n");
        return 2;
    }
    /* Static: kept until the program ends, as everything it read is. */
    static struct file a, b;
    if (load(&a, argv[first]) || load(&b, argv[first + 1]))
        return 2;
    /* The last lines differ if only one has its new line. */
    shortest_edit(&a, &b);
    if (a.count && b.count && kept_a[a.count - 1] && kept_b[b.count - 1] && a.last_complete != b.last_complete) {
        kept_a[a.count - 1] = 0;
        kept_b[b.count - 1] = 0;
    }
    int differ = 0;
    for (long i = 0; i < a.count; i++)
        differ |= !kept_a[i];
    for (long j = 0; j < b.count; j++)
        differ |= !kept_b[j];
    if (!differ)
        return 0;
    if (uni)
        unified(&a, &b);
    else
        normal(&a, &b);
    return 1;
}
