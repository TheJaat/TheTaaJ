/* docread.c - .odt and .docx as plain text or Markdown (docread.h).
 *
 * The parts:
 *   - the archive: minizip reads the zip from memory (no file of its
 *     own is opened); every name in the directory is checked, then only
 *     the entries the format needs are inflated, each counted against
 *     the limits as it comes, its CRC checked at its end;
 *   - the XML: expat, namespaces on, external entities refused, its
 *     billion-laughs protection kept on with tighter bounds; depth,
 *     attributes and their sizes checked in the start handler;
 *   - the reading: one handler for OpenDocument, one for WordprocessingML,
 *     both calling the same writer (headings, paragraphs of runs with
 *     bold and italic, lists, tables, footnotes);
 *   - the writer: a paragraph's runs are kept until its end, then made
 *     into text or Markdown and put in the output, a table's cell, or a
 *     footnote. Every buffer is bounded by limits->output. */
#include "docread.h"

#include <errno.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

#include "expat.h"
#include "unzip.h"

/* ------------------------------------------------------------------ */
/* Limits and errors                                                   */

void docread_default_limits(struct docread_limits *l) {
    l->archive = 64u << 20;
    l->total = 64u << 20;
    l->entry = 32u << 20;
    l->ratio = 100;
    l->ratio_grace = 1u << 20;
    l->entries = 4096;
    l->depth = 256;
    l->attributes = 128;
    l->attribute = 64u << 10;
    l->output = 16u << 20;
}

int docread_set_limit(struct docread_limits *l, const char *name, size_t value) {
    static const struct { const char *name; size_t offset; } names[] = {
        {"archive", offsetof(struct docread_limits, archive)},
        {"total", offsetof(struct docread_limits, total)},
        {"entry", offsetof(struct docread_limits, entry)},
        {"ratio", offsetof(struct docread_limits, ratio)},
        {"ratio_grace", offsetof(struct docread_limits, ratio_grace)},
        {"entries", offsetof(struct docread_limits, entries)},
        {"depth", offsetof(struct docread_limits, depth)},
        {"attributes", offsetof(struct docread_limits, attributes)},
        {"attribute", offsetof(struct docread_limits, attribute)},
        {"output", offsetof(struct docread_limits, output)},
    };
    for (size_t i = 0; i < sizeof names / sizeof names[0]; i++)
        if (strcmp(names[i].name, name) == 0) {
            *(size_t *)((char *)l + names[i].offset) = value;
            return 0;
        }
    return -1;
}

struct why {
    int status;
    char text[256];
};

static int fail(struct why *w, int status, const char *format, ...) {
    if (w->status == DOCREAD_OK) { /* the first reason is the one kept */
        va_list args;
        va_start(args, format);
        w->status = status;
        vsnprintf(w->text, sizeof w->text, format, args);
        va_end(args);
    }
    return -1;
}

/* ------------------------------------------------------------------ */
/* Bounded buffers                                                     */

struct buf {
    char *p;
    size_t n, cap;
};

static void buf_free(struct buf *b) {
    free(b->p);
    b->p = NULL;
    b->n = b->cap = 0;
}

/* Room for N more bytes and a NUL, within LIMIT bytes in all. */
static int buf_room(struct buf *b, size_t n, size_t limit, struct why *w, const char *what) {
    if (n > limit || b->n > limit - n)
        return fail(w, DOCREAD_E_LIMIT, "limit output: %s over %zu bytes", what, limit);
    if (b->n + n + 1 > b->cap) {
        size_t cap = b->cap ? b->cap : 256;
        while (cap < b->n + n + 1)
            cap = cap > SIZE_MAX / 2 ? b->n + n + 1 : cap * 2;
        char *p = realloc(b->p, cap);
        if (!p)
            return fail(w, DOCREAD_E_NOMEM, "out of memory");
        b->p = p;
        b->cap = cap;
    }
    return 0;
}

static int buf_add(struct buf *b, const char *s, size_t n, size_t limit, struct why *w, const char *what) {
    if (buf_room(b, n, limit, w, what) < 0)
        return -1;
    if (n)
        memcpy(b->p + b->n, s, n);
    b->n += n;
    b->p[b->n] = 0;
    return 0;
}

/* ------------------------------------------------------------------ */
/* Styles, lists and footnotes, by name                                */

/* One table for every kind of name, told apart by the key's first byte:
 *   't' an OpenDocument text style, 'L' an OpenDocument list style,
 *   'S' a Word style, 'A' a Word abstract numbering, 'N' a Word
 *   numbering (ref: its abstract one), 'F' a Word footnote's text. */
struct entry {
    char *key;
    unsigned char on, off; /* bold/italic set and cleared */
    signed char level;     /* a heading's level, 0 none, -1 unset */
    uint32_t numbered;     /* list levels that are numbered (bit per level) */
    char *ref;             /* a parent style, or a numbering's abstract one */
    char *text;            /* a footnote's text */
};

struct table {
    struct entry *e;
    size_t n, cap; /* cap a power of two, at most half full */
    uint32_t salt; /* random per table: names chosen to collide in one
                      run do not collide in another (hash flooding) */
};

static uint32_t hash(const struct table *t, const char *s) {
    uint32_t h = 2166136261u ^ t->salt;
    while (*s)
        h = (h ^ (unsigned char)*s++) * 16777619u;
    h ^= h >> 15; /* the salt's bits reach the low bits the index uses */
    h *= 0x2c1b3c6du;
    h ^= h >> 12;
    return h;
}

static struct entry *table_find(struct table *t, char kind, const char *name) {
    if (!t->cap || !name)
        return NULL;
    size_t len = strlen(name);
    char small[128];
    char *key = len + 2 <= sizeof small ? small : malloc(len + 2);
    if (!key)
        return NULL;
    key[0] = kind;
    memcpy(key + 1, name, len + 1);
    struct entry *found = NULL;
    for (size_t i = hash(t, key) & (t->cap - 1);; i = (i + 1) & (t->cap - 1)) {
        if (!t->e[i].key)
            break;
        if (strcmp(t->e[i].key, key) == 0) {
            found = &t->e[i];
            break;
        }
    }
    if (key != small)
        free(key);
    return found;
}

static struct entry *table_get(struct table *t, char kind, const char *name, struct why *w) {
    struct entry *e = table_find(t, kind, name);
    if (e)
        return e;
    if ((t->n + 1) * 2 > t->cap) {
        size_t cap = t->cap ? t->cap * 2 : 64;
        if (!t->cap)
            t->salt = arc4random(); /* chosen before the first key */
        struct entry *grown = calloc(cap, sizeof *grown);
        if (!grown) {
            fail(w, DOCREAD_E_NOMEM, "out of memory");
            return NULL;
        }
        for (size_t i = 0; i < t->cap; i++)
            if (t->e[i].key) {
                size_t j = hash(t, t->e[i].key) & (cap - 1);
                while (grown[j].key)
                    j = (j + 1) & (cap - 1);
                grown[j] = t->e[i];
            }
        free(t->e);
        t->e = grown;
        t->cap = cap;
    }
    size_t len = strlen(name);
    char *key = malloc(len + 2);
    if (!key) {
        fail(w, DOCREAD_E_NOMEM, "out of memory");
        return NULL;
    }
    key[0] = kind;
    memcpy(key + 1, name, len + 1);
    size_t i = hash(t, key) & (t->cap - 1);
    while (t->e[i].key)
        i = (i + 1) & (t->cap - 1);
    memset(&t->e[i], 0, sizeof t->e[i]);
    t->e[i].key = key;
    t->e[i].level = -1;
    t->n++;
    return &t->e[i];
}

static void table_free(struct table *t) {
    for (size_t i = 0; i < t->cap; i++) {
        free(t->e[i].key);
        free(t->e[i].ref);
        free(t->e[i].text);
    }
    free(t->e);
    memset(t, 0, sizeof *t);
}

static int set_string(char **slot, const char *value, struct why *w) {
    char *copy = strdup(value);
    if (!copy)
        return fail(w, DOCREAD_E_NOMEM, "out of memory");
    free(*slot);
    *slot = copy;
    return 0;
}

#define BOLD 1u
#define ITALIC 2u

/* What a style sets and clears of bold and italic, its parents' first (a
 * chain of at most 16: a loop of parents ends there); FLAGS, what it is
 * applied over, with it applied. */
static unsigned style_apply(struct table *t, char kind, const char *name, unsigned flags) {
    struct entry *chain[16];
    int n = 0;
    for (struct entry *e = table_find(t, kind, name); e && n < 16; e = table_find(t, kind, e->ref))
        chain[n++] = e;
    unsigned on = 0, off = 0;
    while (n-- > 0) {
        on = (on & ~(unsigned)chain[n]->off) | chain[n]->on;
        off = (off & ~(unsigned)chain[n]->on) | chain[n]->off;
    }
    return (flags & ~off) | on;
}

static int style_level(struct table *t, char kind, const char *name) {
    int n = 0;
    for (struct entry *e = table_find(t, kind, name); e && n < 16; e = table_find(t, kind, e->ref), n++)
        if (e->level >= 0)
            return e->level;
    return 0;
}

/* ------------------------------------------------------------------ */
/* The writer                                                          */

#define RUN_TEXT 0
#define RUN_RAW 1   /* written as it is: a footnote's mark, "[image]" */
#define RUN_BREAK 2 /* a line break */

struct run {
    size_t off, len;
    unsigned char flags, kind;
};

#define MAX_LEVELS 32

struct level {
    unsigned char numbered, pending, marked;
    unsigned counter;
    size_t width; /* its item's mark ("- ", "12. ") */
    struct entry *style;
};

struct doc {
    const struct docread_limits *lim;
    enum docread_format format;
    struct why *why;
    struct table names;

    struct buf out, notes;
    int last_in_list; /* the last block written was in a list */
    unsigned note_count;

    /* The paragraph being read. */
    int in_para;
    int heading;
    struct buf text;
    struct run *runs;
    size_t nruns, runs_cap;
    int space_before; /* OpenDocument: the last character was a space */

    /* Lists. */
    struct level levels[MAX_LEVELS];
    size_t list_depth; /* may be past MAX_LEVELS: those are drawn as the last */
    /* The last outermost list, when nothing has been written after it:
     * OpenDocument writers (WordGrinder's) may write each item as a list
     * of its own, of the same style, numbered on by text:start-value. */
    struct entry *prev_style;
    unsigned prev_counter;
    int prev_open;

    /* Tables: only the outermost is a table, inner ones are its text. */
    size_t table_depth;
    struct buf row, cell;
    size_t row_cells, rows, columns;
    int in_cell;

    /* A footnote's text is gathered here (one at a time). */
    int in_note;
    struct buf note;
};

static size_t limit_out(struct doc *d) { return d->lim->output; }

static int add(struct doc *d, struct buf *b, const char *s, size_t n) {
    return buf_add(b, s, n, limit_out(d), d->why, "the text");
}

static int adds(struct doc *d, struct buf *b, const char *s) { return add(d, b, s, strlen(s)); }

static void para_begin(struct doc *d, int heading) {
    if (d->in_para++)
        return; /* a paragraph in a paragraph (a frame's): one paragraph */
    d->heading = heading;
    d->text.n = 0;
    d->nruns = 0;
    d->space_before = 1;
}

static int run_add(struct doc *d, const char *s, size_t n, unsigned flags, int kind) {
    if (!d->in_para)
        return 0;
    if (d->nruns && d->runs[d->nruns - 1].kind == kind && kind == RUN_TEXT && d->runs[d->nruns - 1].flags == flags
        && d->runs[d->nruns - 1].off + d->runs[d->nruns - 1].len == d->text.n) {
        d->runs[d->nruns - 1].len += n;
    } else {
        if (d->nruns == d->runs_cap) {
            size_t cap = d->runs_cap ? d->runs_cap * 2 : 32;
            /* A break is a run of no text: the runs are bounded too. */
            if (cap > limit_out(d) / sizeof *d->runs + 1024)
                return fail(d->why, DOCREAD_E_LIMIT, "limit output: a paragraph of too many runs");
            struct run *r = realloc(d->runs, cap * sizeof *r);
            if (!r)
                return fail(d->why, DOCREAD_E_NOMEM, "out of memory");
            d->runs = r;
            d->runs_cap = cap;
        }
        d->runs[d->nruns++] = (struct run){d->text.n, n, (unsigned char)flags, (unsigned char)kind};
    }
    return add(d, &d->text, s, n);
}

/* OpenDocument's text: runs of white space are one space, and none at a
 * paragraph's start (ODF 1.2, 6.1.2). */
static int text_collapsed(struct doc *d, const char *s, size_t n, unsigned flags) {
    size_t start = 0;
    for (size_t i = 0; i < n; i++) {
        int space = s[i] == ' ' || s[i] == '\t' || s[i] == '\n' || s[i] == '\r';
        if (space) {
            if (i > start && run_add(d, s + start, i - start, flags, RUN_TEXT) < 0)
                return -1;
            if (!d->space_before && run_add(d, " ", 1, flags, RUN_TEXT) < 0)
                return -1;
            d->space_before = 1;
            start = i + 1;
        } else {
            d->space_before = 0;
        }
    }
    if (n > start)
        return run_add(d, s + start, n - start, flags, RUN_TEXT);
    return 0;
}

static int is_blank(const char *s, size_t n) {
    for (size_t i = 0; i < n; i++)
        if (s[i] != ' ' && s[i] != '\t')
            return 0;
    return 1;
}

/* Markdown's escapes inside text: what could start emphasis, a link, a
 * tag, a code span or a table's cell. */
static int escape_md(struct doc *d, struct buf *b, const char *s, size_t n) {
    size_t start = 0;
    for (size_t i = 0; i < n; i++) {
        char c = s[i];
        int esc = strchr("\\`*_[]<>#|~", c) != NULL && c != 0;
        if (c == '&' && i + 1 < n && (s[i + 1] == '#' || (s[i + 1] >= 'a' && s[i + 1] <= 'z') || (s[i + 1] >= 'A' && s[i + 1] <= 'Z')))
            esc = 1;
        if (esc) {
            if (add(d, b, s + start, i - start) < 0 || add(d, b, "\\", 1) < 0)
                return -1;
            start = i;
        }
    }
    return add(d, b, s + start, n - start);
}

static const char *const marks[4] = {"", "**", "*", "***"};

/* The paragraph's runs as one line (or lines, at its breaks) into DST.
 * Markdown's emphasis is opened and closed only next to text, never
 * next to the white space beside it ("**a** b", not "**a **b"). */
static int render_runs(struct doc *d, struct buf *dst, int in_cell) {
    size_t first = 0, last = d->nruns;
    /* No breaks or blank runs at either end. */
    while (first < last && (d->runs[first].kind == RUN_BREAK
                            || (d->runs[first].kind == RUN_TEXT && is_blank(d->text.p + d->runs[first].off, d->runs[first].len))))
        first++;
    while (last > first && (d->runs[last - 1].kind == RUN_BREAK
                            || (d->runs[last - 1].kind == RUN_TEXT && is_blank(d->text.p + d->runs[last - 1].off, d->runs[last - 1].len))))
        last--;
    int md = d->format == DOCREAD_MARKDOWN;
    unsigned open = 0;
    struct buf pending = {0}; /* white space not yet written */
    size_t start = dst->n;
    int rc = 0;
    for (size_t i = first; i < last && rc == 0; i++) {
        struct run *r = &d->runs[i];
        const char *s = d->text.p + r->off;
        size_t n = r->len;
        if (r->kind == RUN_BREAK) {
            if (open && md)
                rc = adds(d, dst, marks[open]);
            open = 0;
            pending.n = 0;
            if (rc == 0)
                rc = in_cell ? adds(d, dst, " ") : adds(d, dst, md ? "\\\n" : "\n");
            continue;
        }
        size_t lead = 0, trail = 0;
        if (r->kind == RUN_TEXT) {
            while (lead < n && (s[lead] == ' ' || s[lead] == '\t'))
                lead++;
            while (trail < n - lead && (s[n - 1 - trail] == ' ' || s[n - 1 - trail] == '\t'))
                trail++;
        }
        if (lead == n) {
            rc = add(d, &pending, s, n);
            continue;
        }
        /* White space before the paragraph's first text is no text. */
        if (dst->n > start && (rc = add(d, &pending, s, lead)) < 0)
            break;
        unsigned want = md ? r->flags & (BOLD | ITALIC) : 0;
        if (want != open) {
            if (open)
                rc = adds(d, dst, marks[open]);
            if (rc == 0)
                rc = add(d, dst, pending.p ? pending.p : "", pending.n);
            if (rc == 0 && want)
                rc = adds(d, dst, marks[want]);
            open = want;
        } else {
            rc = add(d, dst, pending.p ? pending.p : "", pending.n);
        }
        pending.n = 0;
        if (rc == 0)
            rc = md && r->kind == RUN_TEXT ? escape_md(d, dst, s + lead, n - lead - trail) : add(d, dst, s + lead, n - lead - trail);
        if (rc == 0)
            rc = add(d, &pending, s + n - trail, trail);
    }
    if (rc == 0 && open && md)
        rc = adds(d, dst, marks[open]);
    buf_free(&pending);
    return rc;
}

/* Markdown: a line of text that would start a block (a list's mark, a
 * quote) gets a backslash before it. One pass into a new buffer: a
 * paragraph of many short lines costs no more than its length. */
static int escape_line_starts(struct doc *d, struct buf *b) {
    struct buf out = {0};
    size_t done = 0; /* b's bytes copied to out so far */
    int escaped = 0;
    for (size_t i = 0; i < b->n; i++) {
        if (i != 0 && b->p[i - 1] != '\n')
            continue;
        size_t at = SIZE_MAX;
        if (b->p[i] == '-' || b->p[i] == '+' || b->p[i] == '=') {
            at = i;
        } else {
            size_t j = i;
            while (j < b->n && j - i < 10 && b->p[j] >= '0' && b->p[j] <= '9')
                j++;
            if (j > i && j < b->n && (b->p[j] == '.' || b->p[j] == ')'))
                at = j;
        }
        if (at != SIZE_MAX) {
            if (add(d, &out, b->p + done, at - done) < 0 || add(d, &out, "\\", 1) < 0) {
                buf_free(&out);
                return -1;
            }
            done = at;
            escaped = 1;
        }
    }
    if (!escaped) { /* b stays as it is */
        buf_free(&out);
        return 0;
    }
    if (add(d, &out, b->p + done, b->n - done) < 0) {
        buf_free(&out);
        return -1;
    }
    buf_free(b);
    *b = out;
    return 0;
}

static size_t visible_depth(struct doc *d) { return d->list_depth < MAX_LEVELS ? d->list_depth : MAX_LEVELS; }

/* A block's lines into the output, each after PREFIX (first line) or
 * INDENT spaces (the rest), with a blank line before it unless it is a
 * list's next item. */
static int put_block(struct doc *d, const char *line, size_t n, const char *prefix, size_t indent, int item) {
    int in_list = d->list_depth > 0;
    if (!in_list)
        d->prev_open = 0;
    if (d->out.n) {
        if (!(item && d->last_in_list) && add(d, &d->out, "\n", 1) < 0)
            return -1;
    }
    d->last_in_list = in_list;
    if (adds(d, &d->out, prefix) < 0)
        return -1;
    size_t start = 0;
    for (size_t i = 0; i <= n; i++) {
        if (i == n || line[i] == '\n') {
            if (start && indent) {
                for (size_t k = 0; k < indent; k++)
                    if (add(d, &d->out, " ", 1) < 0)
                        return -1;
            }
            if (add(d, &d->out, line + start, i - start) < 0 || add(d, &d->out, "\n", 1) < 0)
                return -1;
            start = i + 1;
        }
    }
    return 0;
}

static int para_end(struct doc *d) {
    if (!d->in_para || --d->in_para)
        return 0;
    struct buf line = {0};
    /* In a cell or a footnote (one line each), a break is a space. */
    int rc = render_runs(d, &line, d->in_cell || d->in_note);
    if (rc == 0 && d->format == DOCREAD_MARKDOWN && !d->in_cell && !d->in_note)
        rc = escape_line_starts(d, &line);
    if (rc < 0 || line.n == 0) {
        /* An empty paragraph is no block, but it is an item's first. */
        buf_free(&line);
        return rc;
    }
    if (d->in_note) {
        rc = d->note.n ? add(d, &d->note, " ", 1) : 0;
        if (rc == 0)
            rc = add(d, &d->note, line.p, line.n);
    } else if (d->in_cell) {
        rc = d->cell.n ? add(d, &d->cell, " ", 1) : 0;
        if (rc == 0)
            rc = add(d, &d->cell, line.p, line.n);
    } else if (d->list_depth) {
        size_t depth = visible_depth(d), indent = 0;
        for (size_t i = 0; i + 1 < depth; i++)
            indent += d->levels[i].width;
        struct level *top = &d->levels[depth - 1];
        char prefix[64 + 24];
        int item = 0;
        if (top->pending) {
            top->pending = 0;
            item = top->marked;
            if (top->marked) {
                char mark[24];
                if (top->numbered)
                    snprintf(mark, sizeof mark, "%u. ", top->counter);
                else
                    snprintf(mark, sizeof mark, "- ");
                top->width = strlen(mark);
                snprintf(prefix, sizeof prefix, "%*s%s", (int)(indent < 64 ? indent : 64), "", mark);
            } else {
                top->width = 2;
                snprintf(prefix, sizeof prefix, "%*s", (int)((indent + 2) < 64 ? indent + 2 : 64), "");
            }
        } else {
            snprintf(prefix, sizeof prefix, "%*s", (int)((indent + top->width) < 64 ? indent + top->width : 64), "");
        }
        size_t cont = indent + top->width;
        rc = put_block(d, line.p, line.n, prefix, cont < 64 ? cont : 64, item);
    } else if (d->heading && d->format == DOCREAD_MARKDOWN) {
        char prefix[8];
        int level = d->heading > 6 ? 6 : d->heading;
        memset(prefix, '#', (size_t)level);
        prefix[level] = ' ';
        prefix[level + 1] = 0;
        /* A heading is one line: its breaks become spaces. */
        for (size_t i = 0; i < line.n; i++)
            if (line.p[i] == '\n') {
                line.p[i] = ' ';
                if (i && line.p[i - 1] == '\\')
                    line.p[i - 1] = ' ';
            }
        rc = put_block(d, line.p, line.n, prefix, 0, 0);
    } else {
        rc = put_block(d, line.p, line.n, "", 0, 0);
    }
    buf_free(&line);
    return rc;
}

static void list_push(struct doc *d, int numbered, struct entry *style) {
    /* A new list: a blank line before it, unless it goes on from the
     * list just before it, of the same style. */
    if (d->list_depth == 0 && !(d->prev_open && style && style == d->prev_style))
        d->last_in_list = 0;
    if (d->list_depth < MAX_LEVELS) {
        struct level *l = &d->levels[d->list_depth];
        memset(l, 0, sizeof *l);
        l->numbered = (unsigned char)numbered;
        l->width = 2;
        l->style = style;
    }
    d->list_depth++;
}

static void list_pop(struct doc *d) {
    if (d->list_depth == 1) {
        d->prev_style = d->levels[0].style;
        d->prev_counter = d->levels[0].counter;
        d->prev_open = 1;
    }
    if (d->list_depth)
        d->list_depth--;
}

static void item_begin(struct doc *d, int marked) {
    if (!d->list_depth || d->list_depth > MAX_LEVELS)
        return;
    struct level *l = &d->levels[d->list_depth - 1];
    l->pending = 1;
    l->marked = (unsigned char)marked;
    if (marked)
        l->counter++;
}

static void table_begin(struct doc *d) {
    if (d->table_depth++ == 0) {
        d->rows = 0;
        d->columns = 0;
    }
}

static int row_begin(struct doc *d) {
    if (d->table_depth != 1)
        return 0;
    d->row.n = 0;
    d->row_cells = 0;
    return 0;
}

static void cell_begin(struct doc *d) {
    if (d->table_depth == 1 && !d->in_note) {
        d->cell.n = 0;
        d->in_cell = 1;
    }
}

static int cell_end(struct doc *d) {
    if (d->table_depth == 1 && d->in_cell && !d->in_note) {
        d->in_cell = 0;
        const char *sep = d->format == DOCREAD_MARKDOWN ? (d->row_cells ? " | " : "| ") : (d->row_cells ? " | " : "");
        if (adds(d, &d->row, sep) < 0 || add(d, &d->row, d->cell.p ? d->cell.p : "", d->cell.n) < 0)
            return -1;
        d->row_cells++;
    }
    /* An inner table's cells are the outer cell's paragraphs. */
    return 0;
}

static int row_end(struct doc *d) {
    if (d->table_depth != 1 || d->in_note || !d->row_cells)
        return 0;
    int md = d->format == DOCREAD_MARKDOWN;
    if (md && adds(d, &d->row, " |") < 0)
        return -1;
    if (d->rows == 0) {
        /* The table's first line: a blank line before it. */
        if (d->out.n && add(d, &d->out, "\n", 1) < 0)
            return -1;
        d->columns = d->row_cells;
    }
    if (add(d, &d->out, d->row.p, d->row.n) < 0 || add(d, &d->out, "\n", 1) < 0)
        return -1;
    if (md && d->rows == 0) {
        if (adds(d, &d->out, "|") < 0)
            return -1;
        for (size_t i = 0; i < d->columns; i++)
            if (adds(d, &d->out, " --- |") < 0)
                return -1;
        if (adds(d, &d->out, "\n") < 0)
            return -1;
    }
    d->rows++;
    d->last_in_list = 0;
    d->prev_open = 0;
    return 0;
}

static void table_end(struct doc *d) {
    if (d->table_depth)
        d->table_depth--;
}

/* A footnote: its mark in the text, its text gathered until note_end. */
static int note_begin(struct doc *d, const char *text) {
    if (d->in_note) /* a note in a note: its text is the outer one's */
        return 0;
    char mark[32];
    d->note_count++;
    if (d->format == DOCREAD_MARKDOWN)
        snprintf(mark, sizeof mark, "[^%u]", d->note_count);
    else
        snprintf(mark, sizeof mark, "[%u]", d->note_count);
    if (run_add(d, mark, strlen(mark), 0, RUN_RAW) < 0)
        return -1;
    d->space_before = 0;
    if (text) { /* Word's: read already, from footnotes.xml */
        char head[40];
        snprintf(head, sizeof head, "%s%s ", mark, d->format == DOCREAD_MARKDOWN ? ":" : "");
        if (d->notes.n && adds(d, &d->notes, "\n") < 0)
            return -1;
        if (adds(d, &d->notes, head) < 0 || adds(d, &d->notes, text) < 0 || adds(d, &d->notes, "\n") < 0)
            return -1;
        return 0;
    }
    /* OpenDocument's: its body follows, inside the paragraph. The
     * paragraph's state is kept aside while it is read. */
    d->in_note = 1;
    d->note.n = 0;
    return 0;
}

/* The paragraph a footnote's body interrupts, kept while it is read. */
struct saved_para {
    int in_para, heading, space_before;
    struct buf text;
    struct run *runs;
    size_t nruns, runs_cap;
};

static void para_save(struct doc *d, struct saved_para *s) {
    s->in_para = d->in_para;
    s->heading = d->heading;
    s->space_before = d->space_before;
    s->text = d->text;
    s->runs = d->runs;
    s->nruns = d->nruns;
    s->runs_cap = d->runs_cap;
    memset(&d->text, 0, sizeof d->text);
    d->runs = NULL;
    d->nruns = d->runs_cap = 0;
    d->in_para = 0;
}

static void para_restore(struct doc *d, struct saved_para *s) {
    buf_free(&d->text);
    free(d->runs);
    d->in_para = s->in_para;
    d->heading = s->heading;
    d->space_before = s->space_before;
    d->text = s->text;
    d->runs = s->runs;
    d->nruns = s->nruns;
    d->runs_cap = s->runs_cap;
}

static int note_end(struct doc *d) {
    if (!d->in_note)
        return 0;
    d->in_note = 0;
    char head[40];
    if (d->format == DOCREAD_MARKDOWN)
        snprintf(head, sizeof head, "[^%u]: ", d->note_count);
    else
        snprintf(head, sizeof head, "[%u] ", d->note_count);
    if (d->notes.n && adds(d, &d->notes, "\n") < 0)
        return -1;
    if (adds(d, &d->notes, head) < 0 || add(d, &d->notes, d->note.p ? d->note.p : "", d->note.n) < 0
        || adds(d, &d->notes, "\n") < 0)
        return -1;
    return 0;
}

static int image(struct doc *d) {
    if (!d->in_para) { /* an image on its own: a paragraph of its own */
        para_begin(d, 0);
        if (run_add(d, "[image]", 7, 0, RUN_RAW) < 0)
            return -1;
        return para_end(d);
    }
    d->space_before = 0;
    return run_add(d, "[image]", 7, 0, RUN_RAW);
}

/* ------------------------------------------------------------------ */
/* Element names                                                       */

enum ns { NS_NONE, NS_OFFICE, NS_STYLE, NS_TEXT, NS_TABLE, NS_DRAW, NS_FO, NS_SVG, NS_W, NS_MC };

static const struct {
    const char *uri;
    enum ns ns;
} namespaces[] = {
    {"urn:oasis:names:tc:opendocument:xmlns:office:1.0", NS_OFFICE},
    {"urn:oasis:names:tc:opendocument:xmlns:style:1.0", NS_STYLE},
    {"urn:oasis:names:tc:opendocument:xmlns:text:1.0", NS_TEXT},
    {"urn:oasis:names:tc:opendocument:xmlns:table:1.0", NS_TABLE},
    {"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0", NS_DRAW},
    {"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0", NS_FO},
    {"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0", NS_SVG},
    {"http://schemas.openxmlformats.org/wordprocessingml/2006/main", NS_W},
    {"http://purl.oclc.org/ooxml/wordprocessingml/main", NS_W}, /* strict */
    {"http://schemas.openxmlformats.org/markup-compatibility/2006", NS_MC},
};

#define SEP '\x01' /* between a name's namespace and its local part */

/* NAME as expat gives it ("URI\1local", or "local" with no namespace):
 * its namespace and its local part. */
static enum ns split(const char *name, const char **local) {
    const char *sep = strchr(name, SEP);
    if (!sep) {
        *local = name;
        return NS_NONE;
    }
    *local = sep + 1;
    size_t n = (size_t)(sep - name);
    for (size_t i = 0; i < sizeof namespaces / sizeof namespaces[0]; i++)
        if (strlen(namespaces[i].uri) == n && memcmp(namespaces[i].uri, name, n) == 0)
            return namespaces[i].ns;
    return NS_NONE;
}

static const char *attr(const char **atts, enum ns ns, const char *local) {
    for (size_t i = 0; atts[i]; i += 2) {
        const char *l;
        if (split(atts[i], &l) == ns && strcmp(l, local) == 0)
            return atts[i + 1];
    }
    return NULL;
}

/* What an element was, for its end. */
enum el {
    EL_OTHER,
    EL_SKIP, /* skipped with everything in it */
    EL_PARA,
    EL_SPAN,
    EL_LIST,
    EL_ITEM,
    EL_TABLE,
    EL_ROW,
    EL_CELL,
    EL_NOTE,
    EL_NOTE_BODY,
    EL_BODY,
    EL_STYLES, /* office:styles, office:automatic-styles; w:styles */
    EL_STYLE,
    EL_LIST_STYLE,
    EL_RUN,
    EL_T,
    EL_PPR,
    EL_RPR,
    EL_NUMPR,
    EL_ABSTRACT,
    EL_NUM,
    EL_FOOTNOTE,
    EL_LVL,
};

struct frame {
    unsigned char el;
    unsigned char flags; /* bold/italic before it */
};

/* ------------------------------------------------------------------ */
/* The parse                                                           */

struct parse {
    struct doc *d;
    XML_Parser parser;
    const char *entry;
    int docx;
    int pass; /* PASS_STYLES, PASS_NUMBERING, PASS_NOTES, PASS_BODY */
    struct frame *stack;
    size_t depth;
    size_t skip; /* inside a skipped element: how deep */
    unsigned flags;
    int in_body, in_text, in_styles;
    struct entry *style;      /* the style being read */
    struct entry *abstract;   /* Word: the abstract numbering being read */
    int lvl;                  /* Word: its w:lvl's w:ilvl */
    struct entry *num;        /* Word: the numbering being read */
    /* Word: the paragraph's properties, as w:pPr gives them. */
    char p_style[64];
    char num_id[32];
    int ilvl, outline;
    /* Word: a footnote being read (PASS_NOTES). */
    char note_id[32];
    int note_skip;
    /* OpenDocument: the paragraph a footnote is in, while it is read. */
    struct saved_para saved;
    int saved_valid;
};

enum { PASS_STYLES, PASS_NUMBERING, PASS_NOTES, PASS_BODY };

static void stop(struct parse *p) { XML_StopParser(p->parser, XML_FALSE); }

static void copy_value(char *dst, size_t size, const char *value) {
    snprintf(dst, size, "%s", value ? value : "");
}

static int on_off(const char *value) {
    return !value || !(strcmp(value, "0") == 0 || strcmp(value, "false") == 0 || strcmp(value, "off") == 0
                       || strcmp(value, "none") == 0);
}

/* A Word style's name as a heading's level: "heading 1".."heading 9",
 * "Heading1"; "Title" is a level 1. */
static int heading_name(const char *name) {
    if (!name)
        return 0;
    if (strncasecmp(name, "heading", 7) == 0) {
        const char *s = name + 7;
        if (*s == ' ')
            s++;
        if (*s >= '1' && *s <= '9' && s[1] == 0)
            return *s - '0';
        return 0;
    }
    return strcasecmp(name, "title") == 0 ? 1 : 0;
}

static int odt_start(struct parse *p, enum ns ns, const char *l, const char **atts, struct frame *f) {
    struct doc *d = p->d;
    if (ns == NS_OFFICE && (strcmp(l, "styles") == 0 || strcmp(l, "automatic-styles") == 0)) {
        p->in_styles++;
        f->el = EL_STYLES;
        return 0;
    }
    if (p->in_styles) {
        if (ns == NS_STYLE && strcmp(l, "style") == 0) {
            const char *family = attr(atts, NS_STYLE, "family");
            const char *name = attr(atts, NS_STYLE, "name");
            p->style = NULL;
            if (name && family && strcmp(family, "text") == 0) {
                if (!(p->style = table_get(&d->names, 't', name, d->why)))
                    return -1;
                const char *parent = attr(atts, NS_STYLE, "parent-style-name");
                if (parent && set_string(&p->style->ref, parent, d->why) < 0)
                    return -1;
            }
            f->el = EL_STYLE;
        } else if (ns == NS_STYLE && strcmp(l, "text-properties") == 0 && p->style) {
            const char *weight = attr(atts, NS_FO, "font-weight");
            const char *slant = attr(atts, NS_FO, "font-style");
            if (weight) {
                int bold = strcmp(weight, "bold") == 0 || (weight[0] >= '6' && weight[0] <= '9' && weight[1] == '0' && weight[2] == '0' && !weight[3]);
                p->style->on = (unsigned char)((p->style->on & ~BOLD) | (bold ? BOLD : 0));
                p->style->off = (unsigned char)((p->style->off & ~BOLD) | (bold ? 0 : BOLD));
            }
            if (slant) {
                int italic = strcmp(slant, "italic") == 0 || strcmp(slant, "oblique") == 0;
                p->style->on = (unsigned char)((p->style->on & ~ITALIC) | (italic ? ITALIC : 0));
                p->style->off = (unsigned char)((p->style->off & ~ITALIC) | (italic ? 0 : ITALIC));
            }
        } else if (ns == NS_TEXT && strcmp(l, "list-style") == 0) {
            const char *name = attr(atts, NS_STYLE, "name");
            p->style = name ? table_get(&d->names, 'L', name, d->why) : NULL;
            if (name && !p->style)
                return -1;
            f->el = EL_LIST_STYLE;
        } else if (ns == NS_TEXT && strcmp(l, "list-level-style-number") == 0 && p->style) {
            const char *level = attr(atts, NS_TEXT, "level");
            long n = level ? strtol(level, NULL, 10) : 0;
            if (n >= 1 && n <= 32)
                p->style->numbered |= 1u << (n - 1);
        }
        return 0;
    }
    if (ns == NS_OFFICE && strcmp(l, "text") == 0) {
        p->in_body = 1;
        f->el = EL_BODY;
        return 0;
    }
    if (!p->in_body)
        return 0;
    if (ns == NS_TEXT) {
        if (strcmp(l, "p") == 0 || strcmp(l, "h") == 0) {
            int level = 0;
            if (l[0] == 'h') {
                const char *v = attr(atts, NS_TEXT, "outline-level");
                long n = v ? strtol(v, NULL, 10) : 1;
                level = n < 1 ? 1 : n > 6 ? 6 : (int)n;
            }
            if (d->in_para) { /* a paragraph in a frame in a paragraph */
                if (run_add(d, " ", 1, p->flags, RUN_TEXT) < 0)
                    return -1;
                d->space_before = 1;
            }
            para_begin(d, level);
            f->el = EL_PARA;
        } else if (strcmp(l, "span") == 0) {
            const char *style = attr(atts, NS_TEXT, "style-name");
            if (style) /* the span's style over what it is in */
                p->flags = style_apply(&d->names, 't', style, p->flags);
            f->el = EL_SPAN;
        } else if (strcmp(l, "line-break") == 0) {
            if (run_add(d, "", 0, p->flags, RUN_BREAK) < 0)
                return -1;
            d->space_before = 1;
        } else if (strcmp(l, "tab") == 0) {
            if (run_add(d, "\t", 1, p->flags, RUN_TEXT) < 0)
                return -1;
            d->space_before = 1;
        } else if (strcmp(l, "s") == 0) {
            const char *c = attr(atts, NS_TEXT, "c");
            long n = c ? strtol(c, NULL, 10) : 1;
            if (n < 1)
                n = 1;
            if (n > 64)
                n = 64;
            for (long i = 0; i < n; i++)
                if (run_add(d, " ", 1, p->flags, RUN_TEXT) < 0)
                    return -1;
            d->space_before = 1;
        } else if (strcmp(l, "list") == 0) {
            const char *name = attr(atts, NS_TEXT, "style-name");
            struct entry *style = name ? table_find(&d->names, 'L', name) : NULL;
            size_t depth = d->list_depth; /* this list's level in its style */
            if (!style && depth && depth <= MAX_LEVELS)
                style = d->levels[depth - 1].style; /* a nested list keeps its parent's */
            int numbered = style && depth < 32 && (style->numbered >> depth & 1);
            const char *cont = attr(atts, NS_TEXT, "continue-numbering");
            int goes_on = depth == 0 && d->prev_open && style == d->prev_style && cont && strcmp(cont, "true") == 0;
            list_push(d, numbered, style);
            if (goes_on && d->list_depth == 1)
                d->levels[0].counter = d->prev_counter;
            f->el = EL_LIST;
        } else if (strcmp(l, "list-item") == 0 || strcmp(l, "list-header") == 0) {
            const char *start = attr(atts, NS_TEXT, "start-value");
            if (start && d->list_depth && d->list_depth <= MAX_LEVELS) {
                long n = strtol(start, NULL, 10); /* the item's number */
                d->levels[d->list_depth - 1].counter = n >= 1 && n <= 1000000 ? (unsigned)n - 1 : 0;
            }
            item_begin(d, l[5] == 'i');
            f->el = EL_ITEM;
        } else if (strcmp(l, "note") == 0) {
            f->el = EL_NOTE;
            if (d->in_note || p->saved_valid) {
                f->el = EL_SKIP; /* a note in a note: skipped */
            } else {
                if (note_begin(d, NULL) < 0)
                    return -1;
                /* Its body's paragraphs are its own, not the one it is in. */
                para_save(d, &p->saved);
                p->saved_valid = 1;
            }
        } else if (strcmp(l, "note-citation") == 0 || strcmp(l, "tracked-changes") == 0 || strcmp(l, "sequence-decls") == 0
                   || strcmp(l, "variable-decls") == 0 || strcmp(l, "user-field-decls") == 0 || strcmp(l, "changed-region") == 0
                   || strcmp(l, "bookmark-start") == 0 || strcmp(l, "reference-mark-start") == 0) {
            f->el = EL_SKIP;
        } else if (strcmp(l, "note-body") == 0) {
            f->el = EL_NOTE_BODY;
        }
        return 0;
    }
    if (ns == NS_TABLE) {
        if (strcmp(l, "table") == 0) {
            table_begin(d);
            f->el = EL_TABLE;
        } else if (strcmp(l, "table-row") == 0) {
            row_begin(d);
            f->el = EL_ROW;
        } else if (strcmp(l, "table-cell") == 0) {
            cell_begin(d);
            f->el = EL_CELL;
        } else if (strcmp(l, "covered-table-cell") == 0 || strcmp(l, "table-columns") == 0 || strcmp(l, "table-column") == 0) {
            f->el = EL_SKIP;
        }
        return 0;
    }
    if (ns == NS_DRAW && (strcmp(l, "image") == 0 || strcmp(l, "object") == 0 || strcmp(l, "object-ole") == 0)) {
        if (image(d) < 0)
            return -1;
        f->el = EL_SKIP;
        return 0;
    }
    if (ns == NS_SVG || (ns == NS_OFFICE && (strcmp(l, "annotation") == 0 || strcmp(l, "forms") == 0 || strcmp(l, "event-listeners") == 0))) {
        f->el = EL_SKIP;
        return 0;
    }
    return 0;
}

static int odt_end(struct parse *p, struct frame *f) {
    struct doc *d = p->d;
    switch (f->el) {
    case EL_STYLES: p->in_styles--; break;
    case EL_STYLE:
    case EL_LIST_STYLE: p->style = NULL; break;
    case EL_BODY: p->in_body = 0; break;
    case EL_PARA: return para_end(d);
    case EL_LIST: list_pop(d); break;
    case EL_TABLE: table_end(d); break;
    case EL_ROW: return row_end(d);
    case EL_CELL: return cell_end(d);
    case EL_NOTE:
        if (p->saved_valid) {
            para_restore(d, &p->saved);
            p->saved_valid = 0;
        }
        return note_end(d);
    default: break;
    }
    return 0;
}

static int docx_start(struct parse *p, enum ns ns, const char *l, const char **atts, struct frame *f) {
    struct doc *d = p->d;
    enum el parent = p->depth >= 2 ? (enum el)p->stack[p->depth - 2].el : EL_OTHER;
    if (ns == NS_MC && strcmp(l, "Fallback") == 0) {
        f->el = EL_SKIP;
        return 0;
    }
    if (ns != NS_W)
        return 0;
    const char *val = attr(atts, NS_W, "val");
    if (p->pass == PASS_STYLES) {
        if (strcmp(l, "style") == 0) {
            const char *id = attr(atts, NS_W, "styleId");
            p->style = id ? table_get(&d->names, 'S', id, d->why) : NULL;
            if (id && !p->style)
                return -1;
            if (p->style && p->style->level < 0 && heading_name(id))
                p->style->level = (signed char)heading_name(id);
            f->el = EL_STYLE;
        } else if (p->style) {
            if (strcmp(l, "name") == 0 && heading_name(val)) {
                p->style->level = (signed char)heading_name(val);
            } else if (strcmp(l, "basedOn") == 0 && val) {
                if (set_string(&p->style->ref, val, d->why) < 0)
                    return -1;
            } else if (strcmp(l, "outlineLvl") == 0 && val) {
                long n = strtol(val, NULL, 10);
                if (n >= 0 && n <= 8)
                    p->style->level = (signed char)(n + 1);
            } else if (strcmp(l, "rPr") == 0) {
                f->el = EL_RPR;
            } else if (parent == EL_RPR && (strcmp(l, "b") == 0 || strcmp(l, "i") == 0)) {
                unsigned bit = l[0] == 'b' ? BOLD : ITALIC;
                if (on_off(val)) {
                    p->style->on |= bit;
                    p->style->off &= ~bit;
                } else {
                    p->style->off |= bit;
                    p->style->on &= ~bit;
                }
            }
        }
        return 0;
    }
    if (p->pass == PASS_NUMBERING) {
        if (strcmp(l, "abstractNum") == 0) {
            const char *id = attr(atts, NS_W, "abstractNumId");
            p->abstract = id ? table_get(&d->names, 'A', id, d->why) : NULL;
            if (id && !p->abstract)
                return -1;
            f->el = EL_ABSTRACT;
        } else if (strcmp(l, "lvl") == 0 && p->abstract) {
            const char *ilvl = attr(atts, NS_W, "ilvl");
            p->lvl = ilvl ? (int)strtol(ilvl, NULL, 10) : -1;
            f->el = EL_LVL;
        } else if (strcmp(l, "numFmt") == 0 && parent == EL_LVL && p->abstract && p->lvl >= 0 && p->lvl < 32) {
            if (val && strcmp(val, "bullet") != 0 && strcmp(val, "none") != 0)
                p->abstract->numbered |= 1u << p->lvl;
            else
                p->abstract->numbered &= ~(1u << p->lvl);
        } else if (strcmp(l, "num") == 0) {
            const char *id = attr(atts, NS_W, "numId");
            p->num = id ? table_get(&d->names, 'N', id, d->why) : NULL;
            if (id && !p->num)
                return -1;
            f->el = EL_NUM;
        } else if (strcmp(l, "abstractNumId") == 0 && parent == EL_NUM && p->num && val) {
            if (set_string(&p->num->ref, val, d->why) < 0)
                return -1;
        }
        return 0;
    }
    /* PASS_NOTES (footnotes.xml) and PASS_BODY (document.xml). */
    if (p->pass == PASS_NOTES && strcmp(l, "footnote") == 0) {
        const char *type = attr(atts, NS_W, "type");
        copy_value(p->note_id, sizeof p->note_id, attr(atts, NS_W, "id"));
        p->note_skip = type && strcmp(type, "normal") != 0; /* separators */
        if (p->note_skip) {
            f->el = EL_SKIP;
            return 0;
        }
        d->in_note = 1;
        d->note.n = 0;
        p->in_body = 1;
        f->el = EL_FOOTNOTE;
        return 0;
    }
    if (p->pass == PASS_BODY && strcmp(l, "body") == 0) {
        p->in_body = 1;
        f->el = EL_BODY;
        return 0;
    }
    if (!p->in_body)
        return 0;
    if (strcmp(l, "p") == 0) {
        para_begin(d, 0);
        p->p_style[0] = 0;
        p->num_id[0] = 0;
        p->ilvl = 0;
        p->outline = -1;
        f->el = EL_PARA;
    } else if (strcmp(l, "pPr") == 0 && parent == EL_PARA) {
        f->el = EL_PPR;
    } else if (parent == EL_PPR && strcmp(l, "pStyle") == 0) {
        copy_value(p->p_style, sizeof p->p_style, val);
    } else if (parent == EL_PPR && strcmp(l, "outlineLvl") == 0 && val) {
        long n = strtol(val, NULL, 10);
        if (n >= 0 && n <= 8)
            p->outline = (int)n;
    } else if (parent == EL_PPR && strcmp(l, "numPr") == 0) {
        f->el = EL_NUMPR;
    } else if (parent == EL_NUMPR && strcmp(l, "numId") == 0) {
        copy_value(p->num_id, sizeof p->num_id, val);
    } else if (parent == EL_NUMPR && strcmp(l, "ilvl") == 0 && val) {
        long n = strtol(val, NULL, 10);
        p->ilvl = n < 0 ? 0 : n > 31 ? 31 : (int)n;
    } else if (parent == EL_PPR && (strcmp(l, "rPr") == 0 || strcmp(l, "sectPr") == 0)) {
        f->el = EL_SKIP; /* the paragraph mark's own, a section's */
    } else if (strcmp(l, "r") == 0) {
        p->flags = 0;
        f->el = EL_RUN;
    } else if (strcmp(l, "rPr") == 0 && parent == EL_RUN) {
        f->el = EL_RPR;
    } else if (parent == EL_RPR && strcmp(l, "rStyle") == 0) {
        p->flags = style_apply(&d->names, 'S', val, p->flags);
    } else if (parent == EL_RPR && (strcmp(l, "b") == 0 || strcmp(l, "i") == 0)) {
        unsigned bit = l[0] == 'b' ? BOLD : ITALIC;
        p->flags = on_off(val) ? p->flags | bit : p->flags & ~bit;
    } else if (strcmp(l, "t") == 0) {
        p->in_text = 1;
        f->el = EL_T;
    } else if (strcmp(l, "tab") == 0 && parent == EL_RUN) {
        if (run_add(d, "\t", 1, p->flags, RUN_TEXT) < 0)
            return -1;
    } else if ((strcmp(l, "br") == 0 || strcmp(l, "cr") == 0) && parent == EL_RUN) {
        const char *type = attr(atts, NS_W, "type");
        if (!type || strcmp(type, "textWrapping") == 0)
            if (run_add(d, "", 0, p->flags, RUN_BREAK) < 0)
                return -1;
    } else if (strcmp(l, "noBreakHyphen") == 0) {
        if (run_add(d, "-", 1, p->flags, RUN_TEXT) < 0)
            return -1;
    } else if (strcmp(l, "footnoteReference") == 0 && p->pass == PASS_BODY) {
        struct entry *note = table_find(&d->names, 'F', attr(atts, NS_W, "id"));
        if (note && !d->in_note && note_begin(d, note->text ? note->text : "") < 0)
            return -1;
    } else if (strcmp(l, "drawing") == 0 || strcmp(l, "pict") == 0 || strcmp(l, "object") == 0) {
        if (image(d) < 0)
            return -1;
        f->el = EL_SKIP;
    } else if (strcmp(l, "tbl") == 0) {
        table_begin(d);
        f->el = EL_TABLE;
    } else if (strcmp(l, "tr") == 0) {
        row_begin(d);
        f->el = EL_ROW;
    } else if (strcmp(l, "tc") == 0) {
        cell_begin(d);
        f->el = EL_CELL;
    } else if (strcmp(l, "del") == 0 || strcmp(l, "moveFrom") == 0 || strcmp(l, "tblPr") == 0 || strcmp(l, "tblGrid") == 0
               || strcmp(l, "trPr") == 0 || strcmp(l, "tcPr") == 0 || strcmp(l, "sdtPr") == 0 || strcmp(l, "sectPr") == 0
               || strcmp(l, "instrText") == 0 || strcmp(l, "delText") == 0 || strcmp(l, "footnoteRef") == 0) {
        f->el = EL_SKIP;
    }
    return 0;
}

/* Word has no lists of paragraphs, only paragraphs with a numbering and a
 * level: the writer's lists are made to match each one. */
static void docx_list(struct parse *p) {
    struct doc *d = p->d;
    if (d->in_cell || d->in_note || d->table_depth)
        return;
    if (!p->num_id[0] || strcmp(p->num_id, "0") == 0) {
        while (d->list_depth)
            list_pop(d);
        return;
    }
    struct entry *num = table_find(&d->names, 'N', p->num_id);
    struct entry *abstract = num ? table_find(&d->names, 'A', num->ref) : NULL;
    size_t want = (size_t)p->ilvl + 1;
    while (d->list_depth > want)
        list_pop(d);
    if (d->list_depth == want && want <= MAX_LEVELS) {
        int numbered = abstract && (abstract->numbered >> p->ilvl & 1);
        if (d->levels[want - 1].numbered != numbered) {
            list_pop(d); /* the same level, another kind: a new list */
        }
    }
    while (d->list_depth < want) {
        size_t level = d->list_depth;
        list_push(d, abstract && level < 32 && (abstract->numbered >> level & 1), NULL);
    }
    item_begin(d, 1);
}

static int docx_end(struct parse *p, struct frame *f) {
    struct doc *d = p->d;
    switch (f->el) {
    case EL_STYLE: p->style = NULL; break;
    case EL_ABSTRACT: p->abstract = NULL; break;
    case EL_NUM: p->num = NULL; break;
    case EL_LVL: p->lvl = -1; break;
    case EL_BODY:
        p->in_body = 0;
        while (d->list_depth)
            list_pop(d);
        break;
    case EL_T: p->in_text = 0; break;
    case EL_PARA: {
        if (d->in_para == 1) {
            int level = p->outline >= 0 ? p->outline + 1 : style_level(&d->names, 'S', p->p_style[0] ? p->p_style : NULL);
            if (!level && p->p_style[0])
                level = heading_name(p->p_style);
            d->heading = level;
            if (level)
                p->num_id[0] = 0; /* a numbered heading is a heading */
            docx_list(p);
        }
        return para_end(d);
    }
    case EL_TABLE: table_end(d); break;
    case EL_ROW: return row_end(d);
    case EL_CELL: return cell_end(d);
    case EL_FOOTNOTE: {
        d->in_note = 0;
        p->in_body = 0;
        struct entry *e = table_get(&d->names, 'F', p->note_id, d->why);
        if (!e)
            return -1;
        return set_string(&e->text, d->note.p ? d->note.p : "", d->why);
    }
    default: break;
    }
    return 0;
}

static void XMLCALL on_start(void *data, const XML_Char *name, const XML_Char **atts) {
    struct parse *p = data;
    struct doc *d = p->d;
    if (++p->depth > d->lim->depth) {
        fail(d->why, DOCREAD_E_LIMIT, "limit depth: %s nests elements deeper than %zu", p->entry, d->lim->depth);
        stop(p);
        return;
    }
    /* The frame is plain before anything can stop the parse: an end
     * handler expat still calls finds nothing of an earlier element. */
    struct frame *f = &p->stack[p->depth - 1];
    f->el = EL_OTHER;
    f->flags = (unsigned char)p->flags;
    size_t count = 0;
    for (size_t i = 0; atts[i]; i += 2) {
        count++;
        if (strlen(atts[i + 1]) > d->lim->attribute) {
            fail(d->why, DOCREAD_E_LIMIT, "limit attribute: %s has an attribute value over %zu bytes", p->entry, d->lim->attribute);
            stop(p);
            return;
        }
    }
    if (count > d->lim->attributes) {
        fail(d->why, DOCREAD_E_LIMIT, "limit attributes: %s has an element with over %zu attributes", p->entry, d->lim->attributes);
        stop(p);
        return;
    }
    if (p->skip) {
        p->skip++;
        return;
    }
    const char *local;
    enum ns ns = split(name, &local);
    int rc = p->docx ? docx_start(p, ns, local, atts, f) : odt_start(p, ns, local, atts, f);
    if (rc < 0) {
        stop(p);
        return;
    }
    if (f->el == EL_SKIP)
        p->skip = 1;
}

static void XMLCALL on_end(void *data, const XML_Char *name) {
    (void)name;
    struct parse *p = data;
    if (!p->depth)
        return;
    struct frame *f = &p->stack[p->depth - 1];
    p->depth--;
    if (p->skip) {
        if (--p->skip)
            return;
        if (f->el == EL_SKIP) {
            p->flags = f->flags;
            return;
        }
    }
    int rc = p->docx ? docx_end(p, f) : odt_end(p, f);
    if (f->el == EL_SPAN || f->el == EL_RUN)
        p->flags = f->flags;
    if (rc < 0)
        stop(p);
}

static void XMLCALL on_text(void *data, const XML_Char *s, int len) {
    struct parse *p = data;
    struct doc *d = p->d;
    if (p->skip || !p->in_body || !d->in_para || len <= 0)
        return;
    int rc = 0;
    if (p->docx) {
        /* Word's text as it is, but a line end in it is a space. */
        size_t start = 0, n = (size_t)len;
        for (size_t i = 0; p->in_text && i <= n && rc == 0; i++)
            if (i == n || s[i] == '\n' || s[i] == '\r') {
                if (i > start)
                    rc = run_add(d, s + start, i - start, p->flags, RUN_TEXT);
                if (rc == 0 && i < n)
                    rc = run_add(d, " ", 1, p->flags, RUN_TEXT);
                start = i + 1;
            }
    } else {
        rc = text_collapsed(d, s, (size_t)len, p->flags);
    }
    if (rc < 0)
        stop(p);
}

/* A document type declaration is refused: no .odt or .docx has one, and
 * with none there are no entities but XML's five (expat's billion-laughs
 * protection stays set all the same). */
static void XMLCALL on_doctype(void *data, const XML_Char *name, const XML_Char *system_id, const XML_Char *public_id,
                               int internal_subset) {
    (void)name, (void)system_id, (void)public_id, (void)internal_subset;
    struct parse *p = data;
    fail(p->d->why, DOCREAD_E_XML, "%s: a document type declaration (DOCTYPE), which no .odt or .docx has", p->entry);
    stop(p);
}

/* External entities are refused: none is ever read (and expat's own
 * protection stays on for the internal ones). */
static int XMLCALL on_external(XML_Parser parser, const XML_Char *context, const XML_Char *base,
                               const XML_Char *system_id, const XML_Char *public_id) {
    (void)parser, (void)context, (void)base, (void)system_id, (void)public_id;
    return XML_STATUS_ERROR;
}

static int parse_xml(struct doc *d, const char *entry, const char *xml, size_t size, int docx, int pass) {
    struct parse p = {0};
    p.d = d;
    p.entry = entry;
    p.docx = docx;
    p.pass = pass;
    p.lvl = -1;
    p.outline = -1;
    if (d->lim->depth > SIZE_MAX / sizeof *p.stack - 1)
        return fail(d->why, DOCREAD_E_LIMIT, "limit depth: too large");
    /* One frame per level the limit allows (+1: the one past it is
     * counted, never stored). */
    p.stack = calloc(d->lim->depth + 1, sizeof *p.stack);
    if (!p.stack)
        return fail(d->why, DOCREAD_E_NOMEM, "out of memory");
    p.parser = XML_ParserCreateNS(NULL, SEP);
    if (!p.parser) {
        free(p.stack);
        return fail(d->why, DOCREAD_E_NOMEM, "out of memory");
    }
    XML_SetUserData(p.parser, &p);
    XML_SetElementHandler(p.parser, on_start, on_end);
    XML_SetCharacterDataHandler(p.parser, on_text);
    XML_SetExternalEntityRefHandler(p.parser, on_external);
    XML_SetParamEntityParsing(p.parser, XML_PARAM_ENTITY_PARSING_NEVER);
    /* Billion laughs: expat's protection is on by default (an
     * amplification of 100 past 8 MiB); here past 64 KiB already, and
     * at most 20 times the input. Its allocations likewise. */
    XML_SetStartDoctypeDeclHandler(p.parser, on_doctype);
    int rc = 0;
    if (!XML_SetBillionLaughsAttackProtectionActivationThreshold(p.parser, 64u << 10)
        || !XML_SetBillionLaughsAttackProtectionMaximumAmplification(p.parser, 20.0f)
        || !XML_SetAllocTrackerActivationThreshold(p.parser, 16u << 20)
        || !XML_SetAllocTrackerMaximumAmplification(p.parser, 50.0f)) {
        fail(d->why, DOCREAD_E_XML, "%s: expat refused its protection's settings", entry);
        rc = -1;
    }
    /* XML_Parse takes an int's worth at a time. */
    size_t done = 0;
    while (rc == 0) {
        size_t n = size - done > (1u << 30) ? 1u << 30 : size - done;
        if (XML_Parse(p.parser, xml + done, (int)n, done + n == size) != XML_STATUS_OK) {
            if (d->why->status == DOCREAD_OK)
                fail(d->why, DOCREAD_E_XML, "%s: line %llu: %s", entry, (unsigned long long)XML_GetCurrentLineNumber64(p.parser),
                     XML_ErrorString(XML_GetErrorCode(p.parser)));
            rc = -1;
            break;
        }
        done += n;
        if (done >= size)
            break;
    }
    if (rc == 0 && d->why->status != DOCREAD_OK)
        rc = -1;
    XML_ParserFree(p.parser);
    free(p.stack);
    if (p.saved_valid) /* stopped inside a footnote */
        para_restore(d, &p.saved);
    /* A paragraph, cell or note the document left open is closed. */
    d->in_para = 0;
    d->in_note = 0;
    d->in_cell = 0;
    d->table_depth = 0;
    d->list_depth = 0;
    return rc;
}

/* ------------------------------------------------------------------ */
/* The archive                                                         */

struct memfile {
    const unsigned char *data;
    size_t size, pos;
};

static voidpf ZCALLBACK mem_open(voidpf opaque, const void *name, int mode) {
    (void)name;
    if ((mode & ZLIB_FILEFUNC_MODE_READWRITEFILTER) != ZLIB_FILEFUNC_MODE_READ)
        return NULL;
    struct memfile *m = opaque;
    m->pos = 0;
    return m;
}

static uLong ZCALLBACK mem_read(voidpf opaque, voidpf stream, void *buf, uLong size) {
    (void)opaque;
    struct memfile *m = stream;
    size_t n = m->size - m->pos < size ? m->size - m->pos : size;
    memcpy(buf, m->data + m->pos, n);
    m->pos += n;
    return (uLong)n;
}

static uLong ZCALLBACK mem_write(voidpf opaque, voidpf stream, const void *buf, uLong size) {
    (void)opaque, (void)stream, (void)buf, (void)size;
    return 0;
}

static ZPOS64_T ZCALLBACK mem_tell(voidpf opaque, voidpf stream) {
    (void)opaque;
    return ((struct memfile *)stream)->pos;
}

static long ZCALLBACK mem_seek(voidpf opaque, voidpf stream, ZPOS64_T offset, int origin) {
    (void)opaque;
    struct memfile *m = stream;
    ZPOS64_T base;
    switch (origin) {
    case ZLIB_FILEFUNC_SEEK_SET: base = 0; break;
    case ZLIB_FILEFUNC_SEEK_CUR: base = m->pos; break;
    case ZLIB_FILEFUNC_SEEK_END: base = m->size; break;
    default: return -1;
    }
    if (offset > m->size || base > m->size - offset)
        return -1;
    m->pos = (size_t)(base + offset);
    return 0;
}

static int ZCALLBACK mem_close(voidpf opaque, voidpf stream) {
    (void)opaque, (void)stream;
    return 0;
}

static int ZCALLBACK mem_error(voidpf opaque, voidpf stream) {
    (void)opaque, (void)stream;
    return 0;
}

/* The entries a format reads; nothing else is ever inflated. */
static const char *const wanted[] = {
    "content.xml", "styles.xml",
    "word/document.xml", "word/styles.xml", "word/numbering.xml", "word/footnotes.xml",
};
#define NWANTED (sizeof wanted / sizeof wanted[0])

struct archive {
    unzFile zip;
    struct memfile mem;
    int present[NWANTED];
    unz64_file_pos pos[NWANTED];
    size_t total; /* uncompressed bytes read so far */
};

/* A name in the archive is a relative path of plain parts: not empty,
 * no NUL, no "/" or "\" at its start, no drive ("C:"), no "." or ".."
 * part (either separator). */
static int name_ok(const char *name, size_t len) {
    if (len == 0 || strlen(name) != len)
        return 0;
    if (name[0] == '/' || name[0] == '\\' || (len >= 2 && name[1] == ':'))
        return 0;
    size_t start = 0;
    for (size_t i = 0; i <= len; i++) {
        if (i == len || name[i] == '/' || name[i] == '\\') {
            size_t n = i - start;
            if ((n == 1 && name[start] == '.') || (n == 2 && name[start] == '.' && name[start + 1] == '.'))
                return 0;
            if (n == 0 && i != len) /* "a//b" */
                return 0;
            start = i + 1;
        }
    }
    return 1;
}

static uint32_t le16(const unsigned char *p) { return (uint32_t)p[0] | (uint32_t)p[1] << 8; }
static uint32_t le32(const unsigned char *p) { return le16(p) | le16(p + 2) << 16; }

/* The current entry's name in its local header against the directory's
 * NAME: a zip whose two disagree is refused (a reader that went by the
 * local headers would see other files). The directory's record is where
 * minizip stands (unzGetOffset64); a zip with bytes before it, or whose
 * local header offset is Zip64's, is refused here too (no office
 * document is either at docread's sizes). */
static int local_name_differs(struct archive *a, const char *name, size_t len) {
    const unsigned char *m = a->mem.data;
    size_t size = a->mem.size;
    ZPOS64_T central = unzGetOffset64(a->zip);
    if (central > size || size - central < 46 || le32(m + central) != 0x02014b50)
        return 1;
    uint32_t local = le32(m + central + 42);
    if (local == 0xffffffffu || local > size || size - local < 30 + len || le32(m + local) != 0x04034b50)
        return 1;
    return le16(m + local + 26) != len || memcmp(m + local + 30, name, len) != 0;
}

static int archive_open(struct archive *a, const void *data, size_t size, const struct docread_limits *lim, struct why *w) {
    memset(a, 0, sizeof *a);
    if (size > lim->archive)
        return fail(w, DOCREAD_E_LIMIT, "limit archive: the file is over %zu bytes", lim->archive);
    a->mem.data = data;
    a->mem.size = size;
    zlib_filefunc64_def io = {mem_open, mem_read, mem_write, mem_tell, mem_seek, mem_close, mem_error, &a->mem};
    a->zip = unzOpen2_64("memory", &io);
    if (!a->zip)
        return fail(w, DOCREAD_E_ZIP, "not a zip archive (or a damaged one)");
    unz_global_info64 global;
    if (unzGetGlobalInfo64(a->zip, &global) != UNZ_OK)
        return fail(w, DOCREAD_E_ZIP, "the zip's directory cannot be read");
    if (global.number_entry > lim->entries)
        return fail(w, DOCREAD_E_LIMIT, "limit entries: the zip has %llu entries, over %zu", (unsigned long long)global.number_entry, lim->entries);
    size_t count = 0;
    int rc = unzGoToFirstFile(a->zip);
    while (rc == UNZ_OK) {
        if (++count > lim->entries)
            return fail(w, DOCREAD_E_LIMIT, "limit entries: the zip has over %zu entries", lim->entries);
        char name[1024];
        unz_file_info64 info;
        if (unzGetCurrentFileInfo64(a->zip, &info, name, sizeof name, NULL, 0, NULL, 0) != UNZ_OK)
            return fail(w, DOCREAD_E_ZIP, "entry %zu of the zip cannot be read", count);
        if (info.size_filename >= sizeof name)
            return fail(w, DOCREAD_E_ZIP, "entry %zu of the zip has a name over %zu bytes", count, sizeof name - 1);
        name[info.size_filename] = 0;
        if (!name_ok(name, info.size_filename))
            return fail(w, DOCREAD_E_ZIP, "the zip has an unsafe name (absolute, \"..\", or empty): \"%.80s\"", name);
        if (local_name_differs(a, name, info.size_filename))
            return fail(w, DOCREAD_E_ZIP, "the local header of \"%.80s\" names another entry", name);
        for (size_t i = 0; i < NWANTED; i++)
            if (strcmp(name, wanted[i]) == 0) {
                if (a->present[i])
                    return fail(w, DOCREAD_E_ZIP, "the zip has %s twice", wanted[i]);
                a->present[i] = 1;
                if (unzGetFilePos64(a->zip, &a->pos[i]) != UNZ_OK)
                    return fail(w, DOCREAD_E_ZIP, "%s cannot be found again", wanted[i]);
            }
        rc = unzGoToNextFile(a->zip);
    }
    if (rc != UNZ_END_OF_LIST_OF_FILE)
        return fail(w, DOCREAD_E_ZIP, "the zip's directory is damaged (after entry %zu)", count);
    if (count != global.number_entry)
        return fail(w, DOCREAD_E_ZIP, "the zip's directory says %llu entries, has %zu", (unsigned long long)global.number_entry, count);
    return 0;
}

static int which(const char *name) {
    for (size_t i = 0; i < NWANTED; i++)
        if (strcmp(name, wanted[i]) == 0)
            return (int)i;
    return -1;
}

/* An entry the format wants, inflated whole into *OUT (NUL-terminated),
 * counted against the limits as it comes. 0 if read, 1 if there is no
 * such entry, -1 on an error. */
static int archive_read(struct archive *a, const char *name, const struct docread_limits *lim, struct buf *out, struct why *w) {
    int i = which(name);
    out->n = 0;
    if (i < 0 || !a->present[i])
        return 1;
    if (unzGoToFilePos64(a->zip, &a->pos[i]) != UNZ_OK)
        return fail(w, DOCREAD_E_ZIP, "%s cannot be found", name);
    unz_file_info64 info;
    if (unzGetCurrentFileInfo64(a->zip, &info, NULL, 0, NULL, 0, NULL, 0) != UNZ_OK)
        return fail(w, DOCREAD_E_ZIP, "%s cannot be read", name);
    if (info.flag & 1)
        return fail(w, DOCREAD_E_ZIP, "%s is encrypted", name);
    if (info.compression_method != 0 && info.compression_method != Z_DEFLATED)
        return fail(w, DOCREAD_E_ZIP, "%s is compressed with method %lu (only stored and deflated are read)", name, (unsigned long)info.compression_method);
    if (info.uncompressed_size > lim->entry)
        return fail(w, DOCREAD_E_LIMIT, "limit entry: %s is %llu bytes, over %zu", name, (unsigned long long)info.uncompressed_size, lim->entry);
    if (info.uncompressed_size > lim->total || a->total > lim->total - info.uncompressed_size)
        return fail(w, DOCREAD_E_LIMIT, "limit total: the entries read come to over %zu bytes", lim->total);
    if (unzOpenCurrentFile(a->zip) != UNZ_OK)
        return fail(w, DOCREAD_E_ZIP, "%s cannot be opened", name);
    /* Where its data starts: the compressed size the directory claims
     * must fit between there and the archive's end. And the ratio is
     * taken from the compressed bytes minizip has really read, never
     * from the claim (a claim of the full size would hide a bomb). */
    ZPOS64_T data_start = unzGetCurrentFileZStreamPos64(a->zip);
    if (data_start > a->mem.size || info.compressed_size > a->mem.size - data_start) {
        unzCloseCurrentFile(a->zip);
        return fail(w, DOCREAD_E_ZIP, "%s claims %llu compressed bytes, past the archive's end", name, (unsigned long long)info.compressed_size);
    }
    size_t got = 0;
    int rc = 0;
    for (;;) {
        char chunk[16384];
        int n = unzReadCurrentFile(a->zip, chunk, sizeof chunk);
        if (n < 0) {
            rc = fail(w, DOCREAD_E_ZIP, "%s is damaged (inflate: %d)", name, n);
            break;
        }
        if (n == 0)
            break;
        got += (size_t)n;
        /* The sizes the directory gave are checked again against what
         * comes out: a lying directory gains nothing. */
        if (got > lim->entry) {
            rc = fail(w, DOCREAD_E_LIMIT, "limit entry: %s is over %zu bytes", name, lim->entry);
            break;
        }
        if (a->total + got > lim->total) {
            rc = fail(w, DOCREAD_E_LIMIT, "limit total: the entries read come to over %zu bytes", lim->total);
            break;
        }
        ZPOS64_T consumed = unzGetCurrentFileZStreamPos64(a->zip) - data_start;
        if (got > lim->ratio_grace && (consumed == 0 || got / consumed >= lim->ratio)) {
            rc = fail(w, DOCREAD_E_LIMIT, "limit ratio: %s inflates over %zu times (%zu bytes from %llu): a zip bomb?", name, lim->ratio, got,
                      (unsigned long long)consumed);
            break;
        }
        if (buf_add(out, chunk, (size_t)n, lim->entry, w, name) < 0) {
            rc = -1;
            break;
        }
    }
    int closed = unzCloseCurrentFile(a->zip);
    if (rc == 0 && closed == UNZ_CRCERROR)
        rc = fail(w, DOCREAD_E_ZIP, "%s: its CRC does not match (a damaged zip)", name);
    else if (rc == 0 && closed != UNZ_OK)
        rc = fail(w, DOCREAD_E_ZIP, "%s cannot be closed (%d)", name, closed);
    if (rc == 0 && got != info.uncompressed_size)
        rc = fail(w, DOCREAD_E_ZIP, "%s is %zu bytes, its directory says %llu", name, got, (unsigned long long)info.uncompressed_size);
    if (rc == 0 && out->p == NULL && buf_add(out, "", 0, lim->entry, w, name) < 0)
        rc = -1;
    a->total += got;
    return rc;
}

/* ------------------------------------------------------------------ */
/* The two formats                                                     */

static int read_entry(struct doc *d, struct archive *a, const char *name, int docx, int pass, int required) {
    struct buf xml = {0};
    int rc = archive_read(a, name, d->lim, &xml, d->why);
    if (rc == 1) {
        buf_free(&xml);
        return required ? fail(d->why, DOCREAD_E_FORMAT, "no %s in the archive", name) : 0;
    }
    if (rc == 0)
        rc = parse_xml(d, name, xml.p, xml.n, docx, pass);
    buf_free(&xml);
    return rc;
}

static int read_odt(struct doc *d, struct archive *a) {
    /* styles.xml first: content.xml's styles may name its styles. */
    if (read_entry(d, a, "styles.xml", 0, PASS_STYLES, 0) < 0)
        return -1;
    return read_entry(d, a, "content.xml", 0, PASS_BODY, 1);
}

static int read_docx(struct doc *d, struct archive *a) {
    if (read_entry(d, a, "word/styles.xml", 1, PASS_STYLES, 0) < 0 || read_entry(d, a, "word/numbering.xml", 1, PASS_NUMBERING, 0) < 0
        || read_entry(d, a, "word/footnotes.xml", 1, PASS_NOTES, 0) < 0)
        return -1;
    d->note_count = 0;
    return read_entry(d, a, "word/document.xml", 1, PASS_BODY, 1);
}

static void doc_free(struct doc *d) {
    table_free(&d->names);
    buf_free(&d->out);
    buf_free(&d->notes);
    buf_free(&d->text);
    buf_free(&d->row);
    buf_free(&d->cell);
    buf_free(&d->note);
    free(d->runs);
}

static void report(const struct why *w, char *why, size_t why_size) {
    if (why && why_size)
        snprintf(why, why_size, "%s", w->text);
}

int docread_memory(const void *data, size_t size, enum docread_format format, const struct docread_limits *limits,
                   char **out, size_t *out_size, char *why, size_t why_size) {
    struct docread_limits defaults;
    if (!limits) {
        docread_default_limits(&defaults);
        limits = &defaults;
    }
    struct why w = {0};
    *out = NULL;
    if (out_size)
        *out_size = 0;
    struct archive a;
    struct doc d = {0};
    d.lim = limits;
    d.format = format == DOCREAD_TEXT ? DOCREAD_TEXT : DOCREAD_MARKDOWN;
    d.why = &w;
    int rc = archive_open(&a, data, size, limits, &w);
    if (rc == 0) {
        if (a.present[which("word/document.xml")])
            rc = read_docx(&d, &a);
        else if (a.present[which("content.xml")])
            rc = read_odt(&d, &a);
        else
            rc = fail(&w, DOCREAD_E_FORMAT, "neither an OpenDocument text (no content.xml) nor a Word document (no word/document.xml)");
    }
    if (a.zip)
        unzClose(a.zip);
    /* The footnotes after the text, a blank line between. */
    if (rc == 0 && d.notes.n) {
        if ((d.out.n && add(&d, &d.out, "\n", 1) < 0) || add(&d, &d.out, d.notes.p, d.notes.n) < 0)
            rc = -1;
    }
    if (rc == 0 && !d.out.p && add(&d, &d.out, "", 0) < 0)
        rc = -1;
    if (rc < 0) {
        report(&w, why, why_size);
        doc_free(&d);
        return w.status ? w.status : DOCREAD_E_FORMAT;
    }
    *out = d.out.p;
    if (out_size)
        *out_size = d.out.n;
    d.out.p = NULL;
    doc_free(&d);
    return DOCREAD_OK;
}

int docread_file(const char *path, enum docread_format format, const struct docread_limits *limits, char **out,
                 size_t *out_size, char *why, size_t why_size) {
    struct docread_limits defaults;
    if (!limits) {
        docread_default_limits(&defaults);
        limits = &defaults;
    }
    *out = NULL;
    FILE *f = fopen(path, "rb");
    if (!f) {
        if (why && why_size)
            snprintf(why, why_size, "%s: %s", path, strerror(errno));
        return DOCREAD_E_IO;
    }
    struct why w = {0};
    struct buf data = {0};
    int rc = 0;
    for (;;) {
        char chunk[65536];
        size_t n = fread(chunk, 1, sizeof chunk, f);
        if (n == 0)
            break;
        if (data.n + n > limits->archive) {
            rc = fail(&w, DOCREAD_E_LIMIT, "limit archive: the file is over %zu bytes", limits->archive);
            break;
        }
        if (buf_add(&data, chunk, n, limits->archive, &w, "the file") < 0) {
            rc = -1;
            break;
        }
    }
    if (rc == 0 && ferror(f))
        rc = fail(&w, DOCREAD_E_IO, "%s: %s", path, strerror(errno));
    fclose(f);
    if (rc < 0) {
        report(&w, why, why_size);
        buf_free(&data);
        return w.status;
    }
    rc = docread_memory(data.p ? data.p : "", data.n, format, limits, out, out_size, why, why_size);
    buf_free(&data);
    return rc;
}
