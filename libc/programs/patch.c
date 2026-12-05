/* patch - applies a diff to the files it was made from.
 *
 *   patch [-blNRsE] [-p N] [-i PATCHFILE] [-o OUTFILE] [-r REJECTFILE]
 *         [-d DIR] [-F N] [-c|-n|-u] [FILE]
 *
 * Reads a patch (PATCHFILE, or standard input) made by diff, in any of
 * its three forms: unified (diff -u, git's), context (diff -c) and
 * POSIX's default ("3c3"). Each hunk - lines to keep, remove and add -
 * is looked for where it says it is, then a line further on, a line
 * further back and so on (an offset, which the file's own changes
 * above it explain), first exactly, then with up to F of its outermost
 * context lines not compared (a fuzz; F is 2 unless -F says). A hunk
 * found nowhere is FAILED: written, as a unified hunk, to FILE.rej (or
 * REJECTFILE), and the rest still applied.
 *
 * Which file: the FILE operand, if given, for every part of the patch.
 * Otherwise, of the names in the part's header ("--- old", "+++ new",
 * "Index: name") with -p N's leading N directories taken off (without
 * -p, all of them: the base name), the first that exists. A part that
 * adds to an empty /dev/null makes its new file (and the directories
 * it is in); one whose new name is /dev/null and which leaves nothing
 * removes its file.
 *
 *   -R  the patch backwards: what it adds is removed, and the other way
 *   -N  a part that seems already applied (backwards it fits) is
 *       skipped, its hunks to the rejects; without -N it fails
 *   -b  the file kept as FILE.orig before it is changed
 *   -l  spaces and tabs compared loosely: a run of them matches any run
 *   -o  the result written to OUTFILE, the file itself left alone
 *   -d  DIR made the current directory first
 *   -E  a file left empty is removed
 *   -s  nothing said but errors
 *   -c, -n, -u  accepted: the form is told from the patch itself
 *
 * Says what it does on standard output as GNU patch does ("patching
 * file x", "Hunk #2 succeeded at 14 (offset 3 lines).", "1 out of 2
 * hunks FAILED -- saving rejects to file x.rej"). The exit status is 0
 * if every hunk was applied, 1 if any failed or was skipped, 2 on
 * trouble (a patch that is not one, a file that cannot be read or
 * written).
 *
 * Standard C and POSIX only; the tools check holds it to GNU patch's
 * results, output and exit status (TheTaaJ J50). Not here: ed scripts
 * (-e) and #ifdef output (-D); git's binary patches, renames and modes. */

/* POSIX 2008: getline, getopt, strndup, mkdir, unlink. */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

/* A line: its bytes, without the new line, and whether one ended it. */
struct line {
    char *text;
    size_t length;
    int newline;
};

struct lines {
    struct line *at;
    long count, room;
};

/* A hunk, as one list of lines each kept (' '), removed ('-') or added
 * ('+'), whatever form the patch was in. */
struct hunk {
    long old_start, old_count, new_start, new_count;
    char *ops;
    struct line *lines;
    long count, room;
    char *tail; /* after the second "@@" of a unified header: the function's name */
};

/* A part of the patch: one file's hunks, and the names it gives. */
struct part {
    char *old_name, *new_name, *index_name;
    char *old_header, *new_header; /* the "---" and "+++" lines, for the rejects */
    struct hunk *hunks;
    long count, room;
    long first_line; /* the patch's line the part starts at, for messages */
};

static struct {
    int strip; /* -p; -1: not given, the base name */
    int reverse, forward_only, backup, loose, quiet, remove_empty, fuzz;
    const char *patch_file, *output, *reject_file, *directory, *file;
} opt = { .strip = -1, .fuzz = 2 };

static int trouble; /* exit status 2 */
static int failed_any; /* exit status 1 */

static void no_memory(void)
{
    fprintf(stderr, "patch: out of memory\n");
    exit(2);
}

static void *grow(void *array, long *room, size_t size)
{
    *room = *room ? *room * 2 : 16;
    void *bigger = realloc(array, (size_t)*room * size);
    if (!bigger)
        no_memory();
    return bigger;
}

static char *copy_of(const char *text, size_t length)
{
    char *copy = malloc(length + 1);
    if (!copy)
        no_memory();
    memcpy(copy, text, length);
    copy[length] = 0;
    return copy;
}

static void add_line(struct lines *l, const char *text, size_t length, int newline)
{
    if (l->count == l->room)
        l->at = grow(l->at, &l->room, sizeof *l->at);
    l->at[l->count++] = (struct line){ copy_of(text, length), length, newline };
}

/* Reads a file whole, line by line; -1 if it cannot be opened. */
static int read_lines(FILE *in, struct lines *l)
{
    char *line = NULL;
    size_t size = 0;
    ssize_t n;
    while ((n = getline(&line, &size, in)) >= 0) {
        int newline = n > 0 && line[n - 1] == '\n';
        add_line(l, line, (size_t)n - (size_t)newline, newline);
    }
    free(line);
    return ferror(in) ? -1 : 0;
}

static void free_lines(struct lines *l)
{
    for (long i = 0; i < l->count; i++)
        free(l->at[i].text);
    free(l->at);
    *l = (struct lines){ 0 };
}

/* ---- reading the patch ---- */

static struct lines patch;
static long at; /* the next line of the patch */

static int starts(long i, const char *prefix)
{
    size_t n = strlen(prefix);
    return i < patch.count && patch.at[i].length >= n && memcmp(patch.at[i].text, prefix, n) == 0;
}

/* A number at *s, moved past; -1 if there is none. */
static long number(const char **s)
{
    if (**s < '0' || **s > '9')
        return -1;
    long n = 0;
    while (**s >= '0' && **s <= '9') {
        if (n > (long)1e15)
            return -1;
        n = n * 10 + (**s - '0');
        (*s)++;
    }
    return n;
}

/* "A[,B]": the start and, as a count, how many lines (B - A + 1, or 1;
 * with count_form, B is the count itself, as in unified diffs). */
static int range(const char **s, long *start, long *count, int count_form)
{
    *start = number(s);
    if (*start < 0)
        return -1;
    if (**s == ',') {
        (*s)++;
        long second = number(s);
        if (second < 0)
            return -1;
        if (count_form)
            *count = second;
        else
            *count = second >= *start ? second - *start + 1 : 0;
    } else {
        *count = count_form ? 1 : (*start == 0 ? 0 : 1);
    }
    return 0;
}

static void hunk_add(struct hunk *h, char op, const char *text, size_t length, int newline)
{
    if (h->count == h->room) {
        h->lines = grow(h->lines, &h->room, sizeof *h->lines);
        h->ops = realloc(h->ops, (size_t)h->room);
        if (!h->ops)
            no_memory();
    }
    h->ops[h->count] = op;
    h->lines[h->count++] = (struct line){ copy_of(text, length), length, newline };
}

/* "\ No newline at end of file" after a line: that line has none. */
static void no_newline_marker(struct hunk *h, long last)
{
    if (starts(at, "\\") && last >= 0 && last < h->count) {
        h->lines[last].newline = 0;
        at++;
    }
}

static int malformed(const char *what)
{
    fprintf(stderr, "patch: **** malformed patch at line %ld: %s\n", at + 1, what);
    trouble = 1;
    return -1;
}

/* A unified hunk: "@@ -A,B +C,D @@", then its lines. */
static int unified_hunk(struct hunk *h)
{
    const char *s = patch.at[at].text + 4;
    if (range(&s, &h->old_start, &h->old_count, 1) < 0 || strncmp(s, " +", 2) != 0)
        return malformed("the @@ line");
    s += 2;
    if (range(&s, &h->new_start, &h->new_count, 1) < 0 || strncmp(s, " @@", 3) != 0)
        return malformed("the @@ line");
    h->tail = strdup(s + 3);
    if (!h->tail)
        no_memory();
    at++;
    long old_left = h->old_count, new_left = h->new_count;
    while (old_left > 0 || new_left > 0) {
        if (at >= patch.count)
            return malformed("the hunk ends early");
        struct line *l = &patch.at[at];
        /* An empty line is a kept one whose space was lost (in mail). */
        char op = l->length ? l->text[0] : ' ';
        const char *text = l->length ? l->text + 1 : l->text;
        size_t length = l->length ? l->length - 1 : 0;
        if (op == ' ' && old_left > 0 && new_left > 0) {
            old_left--;
            new_left--;
        } else if (op == '-' && old_left > 0) {
            old_left--;
        } else if (op == '+' && new_left > 0) {
            new_left--;
        } else {
            return malformed("a line the hunk's counts do not have room for");
        }
        hunk_add(h, op, text, length, 1);
        at++;
        no_newline_marker(h, h->count - 1);
    }
    return 0;
}

/* One side of a context hunk: its lines, each "  ", "- ", "+ " or "! ". */
struct side {
    char *ops;
    struct line *lines;
    long count;
};

static int context_side(struct side *side, long count, char removed)
{
    side->ops = malloc((size_t)count + 1);
    side->lines = malloc(((size_t)count + 1) * sizeof *side->lines);
    side->count = 0;
    if (!side->ops || !side->lines)
        no_memory();
    for (long i = 0; i < count; i++) {
        if (at >= patch.count)
            return malformed("the hunk ends early");
        struct line *l = &patch.at[at];
        if (l->length < 2 || l->text[1] != ' ' || !strchr(removed == '-' ? " -!" : " +!", l->text[0]))
            return malformed("a line of a context hunk");
        side->ops[side->count] = l->text[0];
        side->lines[side->count++] = (struct line){ l->text + 2, l->length - 2, 1 };
        at++;
        if (starts(at, "\\")) {
            side->lines[side->count - 1].newline = 0;
            at++;
        }
    }
    return 0;
}

/* "*** A,B ****" and "--- C,D ----": a range, the stars or dashes. */
static int context_range(const char *prefix, const char *suffix, long *start, long *count)
{
    if (!starts(at, prefix))
        return -1;
    const char *s = patch.at[at].text + strlen(prefix);
    if (range(&s, start, count, 0) < 0 || strcmp(s, suffix) != 0)
        return -1;
    return 0;
}

/* A context hunk: "***************", the old side, the new side. Either
 * side's lines are left out when all of them are kept ones. Put
 * together as one list, as a unified hunk would be. */
static int context_hunk(struct hunk *h)
{
    at++; /* the stars */
    if (context_range("*** ", " ****", &h->old_start, &h->old_count) < 0)
        return malformed("the *** line");
    at++;
    struct side old = { 0 }, new = { 0 };
    int result = -1;
    int old_given = context_range("--- ", " ----", &h->new_start, &h->new_count) != 0;
    if (old_given) {
        if (context_side(&old, h->old_count, '-') < 0)
            goto out;
        if (context_range("--- ", " ----", &h->new_start, &h->new_count) < 0) {
            malformed("the --- line");
            goto out;
        }
    }
    at++;
    /* The new side is given if a line of it follows. */
    int new_given = h->new_count > 0 && at < patch.count && patch.at[at].length >= 2 && patch.at[at].text[1] == ' '
                    && strchr(" +!", patch.at[at].text[0]);
    if (new_given && context_side(&new, h->new_count, '+') < 0)
        goto out;
    if (!old_given && !new_given && (h->old_count || h->new_count)) {
        malformed("a hunk with neither side's lines");
        goto out;
    }
    /* A side left out is the other's kept lines. */
    struct side *given = old_given ? &old : &new, *missing = old_given ? &new : &old;
    if (!old_given || !new_given) {
        long expected = old_given ? h->new_count : h->old_count;
        missing->ops = malloc((size_t)expected + 1);
        missing->lines = malloc(((size_t)expected + 1) * sizeof *missing->lines);
        if (!missing->ops || !missing->lines)
            no_memory();
        for (long i = 0; i < given->count; i++)
            if (given->ops[i] == ' ') {
                if (missing->count == expected) {
                    malformed("the hunk's two sides do not agree");
                    goto out;
                }
                missing->ops[missing->count] = ' ';
                missing->lines[missing->count++] = given->lines[i];
            }
        if (missing->count != expected) {
            malformed("the hunk's two sides do not agree");
            goto out;
        }
    }
    /* Walk both: kept lines together; between them, the old side's
     * removed lines, then the new side's added ones. */
    long i = 0, j = 0;
    while (i < old.count || j < new.count) {
        if (i < old.count && j < new.count && old.ops[i] == ' ' && new.ops[j] == ' ') {
            hunk_add(h, ' ', old.lines[i].text, old.lines[i].length, old.lines[i].newline);
            i++;
            j++;
            continue;
        }
        int moved = 0;
        for (; i < old.count && old.ops[i] != ' '; i++, moved = 1)
            hunk_add(h, '-', old.lines[i].text, old.lines[i].length, old.lines[i].newline);
        for (; j < new.count && new.ops[j] != ' '; j++, moved = 1)
            hunk_add(h, '+', new.lines[j].text, new.lines[j].length, new.lines[j].newline);
        if (!moved) {
            malformed("the hunk's two sides do not agree");
            goto out;
        }
    }
    result = 0;
out:
    free(old.ops);
    free(old.lines);
    free(new.ops);
    free(new.lines);
    return result;
}

/* POSIX's default form: "A[,B]{a,c,d}C[,D]", "< " old lines, "---",
 * "> " new lines. No kept lines, so no fuzz. */
static int is_normal_command(long i)
{
    if (i >= patch.count)
        return 0;
    const char *s = patch.at[i].text;
    long a, b;
    if (range(&s, &a, &b, 0) < 0 || !strchr("acd", *s) || !*s)
        return 0;
    s++;
    return range(&s, &a, &b, 0) == 0 && *s == 0;
}

static int normal_hunk(struct hunk *h)
{
    const char *s = patch.at[at].text;
    long old_start, old_count, new_start, new_count;
    range(&s, &old_start, &old_count, 0);
    char command = *s++;
    range(&s, &new_start, &new_count, 0);
    at++;
    /* "5a6,7": after line 5, nothing removed; "5,6d4": nothing added,
     * after line 4. */
    if (command == 'a')
        old_count = 0;
    if (command == 'd')
        new_count = 0;
    h->old_start = old_start;
    h->old_count = old_count;
    h->new_start = new_start;
    h->new_count = new_count;
    for (long i = 0; i < old_count; i++) {
        if (!starts(at, "< "))
            return malformed("an old line (\"< \")");
        hunk_add(h, '-', patch.at[at].text + 2, patch.at[at].length - 2, 1);
        at++;
        no_newline_marker(h, h->count - 1);
    }
    if (command == 'c') {
        if (!starts(at, "---"))
            return malformed("the \"---\" between the old and new lines");
        at++;
    }
    for (long i = 0; i < new_count; i++) {
        if (!starts(at, "> "))
            return malformed("a new line (\"> \")");
        hunk_add(h, '+', patch.at[at].text + 2, patch.at[at].length - 2, 1);
        at++;
        no_newline_marker(h, h->count - 1);
    }
        return 0;
}

/* A header's name: after the prefix, up to a tab (the time follows). */
static char *header_name(long i, size_t prefix)
{
    const char *text = patch.at[i].text + prefix;
    size_t length = patch.at[i].length - prefix;
    const char *tab = memchr(text, '\t', length);
    if (tab)
        length = (size_t)(tab - text);
    while (length && text[length - 1] == ' ')
        length--;
    return copy_of(text, length);
}

static struct hunk *new_hunk(struct part *p)
{
    if (p->count == p->room)
        p->hunks = grow(p->hunks, &p->room, sizeof *p->hunks);
    struct hunk *h = &p->hunks[p->count++];
    *h = (struct hunk){ 0 };
    return h;
}

/* The next part of the patch: 1 if there is one, 0 at the end, -1 if
 * it is broken. Lines that are no part of a diff (mail, git's
 * headers) are passed over. */
static int next_part(struct part *p)
{
    *p = (struct part){ 0 };
    char *index_name = NULL;
    for (; at < patch.count; at++) {
        if (starts(at, "Index: ")) {
            free(index_name);
            index_name = header_name(at, 7);
            continue;
        }
        int unified = starts(at, "--- ") && starts(at + 1, "+++ ") && starts(at + 2, "@@ -");
        int context = starts(at, "*** ") && starts(at + 1, "--- ") && starts(at + 2, "***************");
        if (unified || context || is_normal_command(at))
            break;
    }
    if (at >= patch.count) {
        free(index_name);
        return 0;
    }
    p->index_name = index_name;
    p->first_line = at + 1;
    if (!is_normal_command(at)) {
        int unified = starts(at, "--- ");
        p->old_name = header_name(at, 4);
        p->new_name = header_name(at + 1, 4);
        p->old_header = copy_of(patch.at[at].text, patch.at[at].length);
        p->new_header = copy_of(patch.at[at + 1].text, patch.at[at + 1].length);
        if (!unified) {
            /* Context: "*** old", "--- new"; the rejects say them as
             * unified ones do. */
            p->old_header[0] = p->old_header[1] = p->old_header[2] = '-';
            p->new_header[0] = p->new_header[1] = p->new_header[2] = '+';
        }
        at += 2;
        while (unified ? starts(at, "@@ -") : starts(at, "***************"))
            if ((unified ? unified_hunk(new_hunk(p)) : context_hunk(new_hunk(p))) < 0)
                return -1;
    } else {
        while (is_normal_command(at))
            if (normal_hunk(new_hunk(p)) < 0)
                return -1;
    }
    return 1;
}

/* ---- applying it ---- */

static int is_null(const char *name)
{
    return !name || strcmp(name, "/dev/null") == 0;
}

/* The name with -p's directories taken off; NULL if it has fewer. */
static const char *stripped(const char *name)
{
    if (is_null(name) || !*name)
        return NULL;
    if (opt.strip < 0) {
        const char *slash = strrchr(name, '/');
        return slash ? slash + 1 : name;
    }
    const char *s = name;
    for (int n = 0; n < opt.strip; n++) {
        const char *slash = strchr(s, '/');
        if (!slash)
            return NULL;
        s = slash + 1;
        while (*s == '/')
            s++;
    }
    return *s ? s : NULL;
}

static int exists(const char *name)
{
    struct stat st;
    return name && stat(name, &st) == 0;
}

static void reverse_hunk(struct hunk *h)
{
    long start = h->old_start, count = h->old_count;
    h->old_start = h->new_start;
    h->old_count = h->new_count;
    h->new_start = start;
    h->new_count = count;
    for (long i = 0; i < h->count; i++)
        h->ops[i] = h->ops[i] == '-' ? '+' : h->ops[i] == '+' ? '-' : ' ';
}

static int is_blank(char c)
{
    return c == ' ' || c == '\t';
}

/* The next character of a line seen loosely (-l): a run of spaces and
 * tabs is one space, and there are none at either end; -1 at the end. */
static int loose_char(const struct line *l, size_t *i)
{
    if (*i < l->length && is_blank(l->text[*i])) {
        int leading = *i == 0;
        while (*i < l->length && is_blank(l->text[*i]))
            (*i)++;
        if (*i == l->length)
            return -1;
        if (!leading)
            return ' ';
    }
    return *i < l->length ? (unsigned char)l->text[(*i)++] : -1;
}

/* Whether two lines are the same: exactly, or loosely with -l. */
static int same(const struct line *a, const struct line *b)
{
    if (!opt.loose)
        return a->length == b->length && memcmp(a->text, b->text, a->length) == 0;
    size_t i = 0, j = 0;
    for (;;) {
        int ca = loose_char(a, &i), cb = loose_char(b, &j);
        if (ca != cb)
            return 0;
        if (ca < 0)
            return 1;
    }
}

/* The old lines of a hunk (kept and removed), in order. */
static long old_lines(const struct hunk *h, const struct line **out)
{
    long n = 0;
    for (long i = 0; i < h->count; i++)
        if (h->ops[i] != '+')
            out[n++] = &h->lines[i];
    return n;
}

/* Whether the hunk's old lines, but `skip_lead` and `skip_trail` kept
 * ones at its ends, are the file's from line `pos` (0-based). */
static int fits(const struct lines *file, long pos, const struct line **old, long n, long skip_lead, long skip_trail)
{
    long compared = n - skip_lead - skip_trail;
    if (pos < 0 || pos + compared > file->count)
        return 0;
    for (long k = 0; k < compared; k++)
        if (!same(&file->at[pos + k], old[skip_lead + k]))
            return 0;
    return 1;
}

/* Looks for a hunk: from where it says (with the offset so far), then
 * further and nearer by turns, not before `floor` (where the last hunk
 * ended). The fuzz and offset it was found with; -1 if nowhere. */
static long locate(const struct lines *file, const struct hunk *h, const struct line **old, long n, long offset,
                   long floor, int *fuzz_used)
{
    long lead = 0, trail = 0;
    while (lead < h->count && h->ops[lead] == ' ')
        lead++;
    for (long i = h->count - 1; i >= 0 && h->ops[i] == ' '; i--)
        trail++;
    if (lead == h->count)
        trail = 0; /* all kept lines: none counted twice */
    long expected = (h->old_count ? h->old_start - 1 : h->old_start) + offset;
    for (int fuzz = 0; fuzz <= opt.fuzz; fuzz++) {
        long skip_lead = fuzz < lead ? fuzz : lead, skip_trail = fuzz < trail ? fuzz : trail;
        if (fuzz > 0 && skip_lead + skip_trail == 0)
            break;
        /* With all its old lines fuzzed away a hunk would fit anywhere. */
        if (n > 0 && skip_lead + skip_trail >= n)
            break;
        long compared = n - skip_lead - skip_trail;
        long last = file->count - compared;
        for (long distance = 0;; distance++) {
            long forward = expected + distance, back = expected - distance;
            int forward_in = forward >= floor && forward <= last, back_in = distance && back >= floor && back <= last;
            if (!forward_in && !back_in && forward > last && back < floor)
                break;
            if (forward_in && fits(file, forward + skip_lead, old, n, skip_lead, skip_trail)) {
                *fuzz_used = fuzz;
                return forward;
            }
            if (back_in && fits(file, back + skip_lead, old, n, skip_lead, skip_trail)) {
                *fuzz_used = fuzz;
                return back;
            }
        }
    }
    return -1;
}

static const char *plural(long n, const char *one, const char *more)
{
    return n == 1 ? one : more;
}

/* The rejected hunks of a part, as a unified diff, to `name`. */
static void write_rejects(const struct part *p, const char *target, const char *name, const long *rejected, long count)
{
    FILE *out = fopen(name, "w");
    if (!out) {
        fprintf(stderr, "patch: %s: %s\n", name, strerror(errno));
        trouble = 1;
        return;
    }
    if (p->old_header)
        fprintf(out, "%s\n%s\n", p->old_header, p->new_header);
    else
        fprintf(out, "--- %s\n+++ %s\n", target, target);
    for (long r = 0; r < count; r++) {
        const struct hunk *h = &p->hunks[rejected[r]];
        /* Unified ranges: a count of 0 says the line before. */
        fprintf(out, "@@ -%ld", h->old_start);
        if (h->old_count != 1)
            fprintf(out, ",%ld", h->old_count);
        fprintf(out, " +%ld", h->new_start);
        if (h->new_count != 1)
            fprintf(out, ",%ld", h->new_count);
        fprintf(out, " @@%s\n", h->tail ? h->tail : "");
        for (long i = 0; i < h->count; i++) {
            fputc(h->ops[i], out);
            fwrite(h->lines[i].text, 1, h->lines[i].length, out);
            fputc('\n', out);
            if (!h->lines[i].newline)
                fputs("\\ No newline at end of file\n", out);
        }
    }
    if (fclose(out) != 0) {
        fprintf(stderr, "patch: %s: %s\n", name, strerror(errno));
        trouble = 1;
    }
}

/* The directories a new file is in, made. */
static int make_parents(const char *name)
{
    char *path = strdup(name);
    if (!path)
        no_memory();
    for (char *slash = strchr(path + 1, '/'); slash; slash = strchr(slash + 1, '/')) {
        *slash = 0;
        if (mkdir(path, 0777) != 0 && errno != EEXIST) {
            fprintf(stderr, "patch: %s: %s\n", path, strerror(errno));
            free(path);
            return -1;
        }
        *slash = '/';
    }
    free(path);
    return 0;
}

static int write_file(const char *name, const struct lines *result, mode_t mode)
{
    if (make_parents(name) < 0)
        return -1;
    FILE *out = fopen(name, "w");
    if (!out) {
        fprintf(stderr, "patch: %s: %s\n", name, strerror(errno));
        return -1;
    }
    for (long i = 0; i < result->count; i++) {
        fwrite(result->at[i].text, 1, result->at[i].length, out);
        if (result->at[i].newline)
            fputc('\n', out);
    }
    if (fclose(out) != 0) {
        fprintf(stderr, "patch: %s: %s\n", name, strerror(errno));
        return -1;
    }
    if (mode && chmod(name, mode & 07777) != 0) {
        fprintf(stderr, "patch: %s: %s\n", name, strerror(errno));
        return -1;
    }
    return 0;
}

/* Every hunk of the part tried on `file`; the result in `result`. The
 * hunks that did not fit, by number, in `rejected`. Returns how many
 * applied. With `quiet`, nothing said (trying it backwards). */
static long apply(const struct part *p, const struct lines *file, struct lines *result, long *rejected, long *rejected_count,
                  int quiet)
{
    long offset = 0, done = 0, applied = 0;
    const struct line **old = NULL;
    long old_room = 0;
    *rejected_count = 0;
    for (long k = 0; k < p->count; k++) {
        const struct hunk *h = &p->hunks[k];
        if (h->count > old_room) {
            old_room = h->count;
            old = realloc(old, (size_t)old_room * sizeof *old);
            if (!old)
                no_memory();
        }
        long n = old_lines(h, old);
        int fuzz = 0;
        long pos = locate(file, h, old, n, offset, done, &fuzz);
        if (pos < 0) {
            rejected[(*rejected_count)++] = k;
            /* Where it was to go in the new file, as GNU says it. */
            if (!quiet)
                printf("Hunk #%ld FAILED at %ld.\n", k + 1, h->new_start);
            continue;
        }
        long base = h->old_count ? h->old_start - 1 : h->old_start;
        offset = pos - base;
        if (!quiet && (offset || fuzz)) {
            printf("Hunk #%ld succeeded at %ld", k + 1, h->new_start + offset);
            if (fuzz)
                printf(" with fuzz %d", fuzz);
            if (offset)
                printf(" (offset %ld %s)", offset, plural(labs(offset), "line", "lines"));
            printf(".\n");
        }
        for (long i = done; i < pos; i++)
            add_line(result, file->at[i].text, file->at[i].length, file->at[i].newline);
        /* The hunk: its kept lines are the file's own (as they are,
         * where fuzz did not compare them), its removed ones gone. */
        long cursor = pos;
        for (long i = 0; i < h->count; i++) {
            if (h->ops[i] == '+') {
                add_line(result, h->lines[i].text, h->lines[i].length, h->lines[i].newline);
            } else {
                if (h->ops[i] == ' ')
                    add_line(result, file->at[cursor].text, file->at[cursor].length, file->at[cursor].newline);
                cursor++;
            }
        }
        done = cursor;
        applied++;
    }
    for (long i = done; i < file->count; i++)
        add_line(result, file->at[i].text, file->at[i].length, file->at[i].newline);
    free(old);
    return applied;
}

/* Whether the part was made from nothing (a new file). */
static int creates(const struct part *p)
{
    if (p->old_header && is_null(opt.reverse ? p->new_name : p->old_name))
        return 1;
    return p->count == 1 && p->hunks[0].old_count == 0 && p->hunks[0].old_start == 0;
}

/* Whether the part leaves no file (its new name /dev/null). */
static int removes(const struct part *p)
{
    return p->old_header && is_null(opt.reverse ? p->old_name : p->new_name);
}

static void patch_part(struct part *p)
{
    if (opt.reverse)
        for (long k = 0; k < p->count; k++)
            reverse_hunk(&p->hunks[k]);
    const char *target = opt.file;
    if (!target) {
        const char *names[3] = { stripped(p->old_name), stripped(p->new_name), stripped(p->index_name) };
        for (int i = 0; i < 3 && !target; i++)
            if (exists(names[i]))
                target = names[i];
        if (!target && creates(p))
            target = names[1] ? names[1] : names[0];
        if (!target) {
            if (!opt.quiet) {
                printf("can't find file to patch at input line %ld\n", p->first_line);
                printf("No file to patch.  Skipping patch.\n");
                printf("%ld out of %ld %s ignored\n", p->count, p->count, plural(p->count, "hunk", "hunks"));
            }
            failed_any = 1;
            return;
        }
    }
    if (!opt.quiet && opt.output)
        printf("patching file %s (read from %s)\n", opt.output, target);
    else if (!opt.quiet)
        printf("patching file %s\n", target);
    fflush(stdout);
    struct lines file = { 0 }, result = { 0 };
    struct stat st = { 0 };
    int existed = stat(target, &st) == 0;
    if (existed) {
        FILE *in = fopen(target, "r");
        if (!in || read_lines(in, &file) < 0) {
            fprintf(stderr, "patch: %s: %s\n", target, strerror(errno));
            if (in)
                fclose(in);
            trouble = 1;
            free_lines(&file);
            return;
        }
        fclose(in);
    }
    long *rejected = malloc(((size_t)p->count + 1) * sizeof *rejected), rejected_count = 0;
    if (!rejected)
        no_memory();
    /* Already applied? The first hunk fits nowhere forwards but fits
     * backwards (and the patch is not one that makes a file). */
    int skipped = 0;
    if (opt.forward_only && p->count > 0) {
        struct lines trial = { 0 }, back = { 0 };
        long trial_rejected = 0;
        struct part first = *p;
        first.count = 1;
        apply(&first, &file, &trial, rejected, &trial_rejected, 1);
        free_lines(&trial);
        if (trial_rejected) {
            struct hunk reversed = p->hunks[0];
            reversed.ops = malloc((size_t)reversed.count + 1);
            if (!reversed.ops)
                no_memory();
            memcpy(reversed.ops, p->hunks[0].ops, (size_t)reversed.count);
            reverse_hunk(&reversed);
            first.hunks = &reversed;
            apply(&first, &file, &back, rejected, &trial_rejected, 1);
            free(reversed.ops);
            free_lines(&back);
            skipped = !trial_rejected;
        }
    }
    if (skipped) {
        if (!opt.quiet)
            printf("Reversed (or previously applied) patch detected!  Skipping patch.\n");
        for (long k = 0; k < p->count; k++)
            rejected[k] = k;
        rejected_count = p->count;
    } else {
        apply(p, &file, &result, rejected, &rejected_count, opt.quiet);
    }
    const char *output = opt.output ? opt.output : target;
    if (!skipped) {
        int empty = result.count == 0;
        if (opt.backup && existed && !opt.output) {
            size_t length = strlen(target);
            char *orig = malloc(length + 6);
            if (!orig)
                no_memory();
            memcpy(orig, target, length);
            memcpy(orig + length, ".orig", 6);
            if (write_file(orig, &file, st.st_mode) < 0)
                trouble = 1;
            free(orig);
        }
        if (empty && !opt.output && (removes(p) || opt.remove_empty)) {
            if (existed && unlink(target) != 0) {
                fprintf(stderr, "patch: %s: %s\n", target, strerror(errno));
                trouble = 1;
            }
        } else if (write_file(output, &result, existed && !opt.output ? st.st_mode : 0) < 0) {
            trouble = 1;
        }
    }
    if (rejected_count) {
        failed_any = 1;
        const char *reject = opt.reject_file;
        char *made = NULL;
        if (!reject) {
            size_t length = strlen(output);
            made = malloc(length + 5);
            if (!made)
                no_memory();
            memcpy(made, output, length);
            memcpy(made + length, ".rej", 5);
            reject = made;
        }
        if (!opt.quiet)
            printf("%ld out of %ld %s %s -- saving rejects to file %s\n", rejected_count, p->count,
                   plural(p->count, "hunk", "hunks"), skipped ? "ignored" : "FAILED", reject);
        write_rejects(p, target, reject, rejected, rejected_count);
        free(made);
    }
    fflush(stdout);
    free(rejected);
    free_lines(&file);
    free_lines(&result);
}

static void free_part(struct part *p)
{
    for (long k = 0; k < p->count; k++) {
        struct hunk *h = &p->hunks[k];
        for (long i = 0; i < h->count; i++)
            free(h->lines[i].text);
        free(h->lines);
        free(h->ops);
        free(h->tail);
    }
    free(p->hunks);
    free(p->old_name);
    free(p->new_name);
    free(p->index_name);
    free(p->old_header);
    free(p->new_header);
}

static void usage(void)
{
    fprintf(stderr, "usage: patch [-blNRsE] [-p N] [-i PATCHFILE] [-o OUTFILE] [-r REJECTFILE] [-d DIR] [-F N] [-c|-n|-u] [FILE]\n");
    exit(2);
}

static int count_argument(const char *s)
{
    char *end;
    long n = strtol(s, &end, 10);
    if (*s == 0 || *end || n < 0 || n > 1000)
        usage();
    return (int)n;
}

int main(int argc, char **argv)
{
    int c;
    while ((c = getopt(argc, argv, "bcd:EF:i:lnNo:p:r:Rsu")) != -1) {
        switch (c) {
        case 'b': opt.backup = 1; break;
        case 'c': case 'n': case 'u': break;
        case 'd': opt.directory = optarg; break;
        case 'E': opt.remove_empty = 1; break;
        case 'F': opt.fuzz = count_argument(optarg); break;
        case 'i': opt.patch_file = optarg; break;
        case 'l': opt.loose = 1; break;
        case 'N': opt.forward_only = 1; break;
        case 'o': opt.output = optarg; break;
        case 'p': opt.strip = count_argument(optarg); break;
        case 'r': opt.reject_file = optarg; break;
        case 'R': opt.reverse = 1; break;
        case 's': opt.quiet = 1; break;
        default: usage();
        }
    }
    if (argc - optind > 1)
        usage();
    if (optind < argc)
        opt.file = argv[optind];
    /* The patch is read before -d: its name is the caller's. */
    FILE *in = opt.patch_file ? fopen(opt.patch_file, "r") : stdin;
    if (!in) {
        fprintf(stderr, "patch: %s: %s\n", opt.patch_file, strerror(errno));
        return 2;
    }
    if (read_lines(in, &patch) < 0) {
        fprintf(stderr, "patch: %s: %s\n", opt.patch_file ? opt.patch_file : "standard input", strerror(errno));
        return 2;
    }
    if (in != stdin)
        fclose(in);
    if (opt.directory && chdir(opt.directory) != 0) {
        fprintf(stderr, "patch: %s: %s\n", opt.directory, strerror(errno));
        return 2;
    }
    int parts = 0;
    for (;;) {
        struct part p;
        int got = next_part(&p);
        if (got < 0) {
            free_part(&p);
            return 2;
        }
        if (got == 0)
            break;
        parts++;
        patch_part(&p);
        free_part(&p);
        if (trouble)
            break;
    }
    if (!parts && !trouble) {
        fprintf(stderr, "patch: **** Only garbage was found in the patch input.\n");
        return 2;
    }
    free_lines(&patch);
    return trouble ? 2 : failed_any ? 1 : 0;
}
