/* awk - a language for text: patterns, and what to do with the lines
 * that match them.
 *
 *   awk [-F FS] [-v NAME=VALUE]... 'PROGRAM' [ARGUMENT...]
 *   awk [-F FS] [-v NAME=VALUE]... -f FILE... [ARGUMENT...]
 *
 * POSIX's awk: BEGIN and END, patterns and ranges of them, functions
 * (arrays by reference), associative arrays (SUBSEP for several
 * subscripts, `in`, delete), fields ($0, $N, NF, all of which can be
 * assigned), getline in all its forms, print and printf to files (>,
 * >>) and pipes (|), and the built-in functions: length, substr, index,
 * split, sub, gsub, match, sprintf, sin, cos, atan2, exp, log, sqrt,
 * int, rand, srand, tolower, toupper, system, close, fflush. The
 * variables: NR, NF, FNR, FS, OFS, ORS, RS (one character, or "" for
 * paragraphs), SUBSEP, RSTART, RLENGTH, FILENAME, CONVFMT, OFMT,
 * ENVIRON, ARGC, ARGV. ARGUMENTs are files ("-" is standard input) or
 * NAME=VALUE, which is done when it is reached. Regular expressions are
 * POSIX's extended ones (regcomp: musl's on TheTaaJ).
 *
 * As gawk does where POSIX leaves it open: "length arr" is how many
 * are in it, split(s, a, "") splits into characters, a field separator
 * of one character but space is that character, a number printed is an
 * integer if it is one, `nextfile` and `delete arr` are there.
 *
 * The exit status is exit's, or 2 for a bad program or input.
 *
 * Standard C and POSIX only: the tools check holds it to gawk, program
 * by program (TheTaaJ J91). On TheTaaJ, which has no fork, pipes and
 * system() start their commands with posix_spawn (popen, system). */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <ctype.h>
#include <errno.h>
#include <math.h>
#include <regex.h>
#include <setjmp.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

/* ---- Memory, strings ---- */

static void no_memory(void)
{
    fprintf(stderr, "awk: out of memory\n");
    exit(2);
}

static void *grow(void *p, size_t size)
{
    if (!(p = realloc(p, size ? size : 1)))
        no_memory();
    return p;
}

static const char *program_name = "awk";
static int source_line = 1;

static void fatal(const char *why, ...)
{
    va_list list;
    va_start(list, why);
    fprintf(stderr, "%s: ", program_name);
    vfprintf(stderr, why, list);
    fputc('\n', stderr);
    va_end(list);
    fflush(stdout);
    exit(2);
}

/* A string, counted: shared by the values that hold it. */
typedef struct Str {
    int refs;
    size_t length;
    char s[];
} Str;

static Str *str_new(const char *s, size_t n)
{
    Str *t = grow(NULL, sizeof *t + n + 1);
    t->refs = 1;
    t->length = n;
    if (n)
        memcpy(t->s, s, n);
    t->s[n] = 0;
    return t;
}

static Str *str_of(const char *s)
{
    return str_new(s, strlen(s));
}

static Str *str_ref(Str *t)
{
    t->refs++;
    return t;
}

static void str_unref(Str *t)
{
    if (t && --t->refs == 0)
        free(t);
}

/* A growing buffer. */
typedef struct {
    char *s;
    size_t length, room;
} Buffer;

static void buffer_add(Buffer *b, const char *s, size_t n)
{
    if (b->length + n + 1 > b->room) {
        b->room = (b->length + n + 1) * 2;
        b->s = grow(b->s, b->room);
    }
    memcpy(b->s + b->length, s, n);
    b->length += n;
    b->s[b->length] = 0;
}

static void buffer_char(Buffer *b, char c)
{
    buffer_add(b, &c, 1);
}

static Str *buffer_str(Buffer *b)
{
    Str *t = str_new(b->s ? b->s : "", b->length);
    free(b->s);
    *b = (Buffer){0};
    return t;
}

/* ---- Values ---- */

enum { NUM = 1, STR = 2, STRNUM = 4, UNINIT = 8 };

typedef struct {
    int type;
    double n;
    Str *s;
} Value;

static void value_free(Value *v)
{
    if (v->s)
        str_unref(v->s);
    v->s = NULL;
    v->type = UNINIT;
}

static Value value_copy(const Value *v)
{
    Value c = *v;
    if (c.s)
        str_ref(c.s);
    return c;
}

static Value number(double n)
{
    return (Value){NUM, n, NULL};
}

static Value string(Str *s)
{
    return (Value){STR, 0, s};
}

/* The leading number of a string, as awk reads it: blanks, a sign,
 * digits, a point, digits, an exponent. `whole`: all of it was one. */
static double scan_number(const char *s, int *whole)
{
    const char *p = s;
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\f' || *p == '\r' || *p == '\v')
        p++;
    const char *start = p;
    if (*p == '+' || *p == '-')
        p++;
    int digits = 0;
    while (isdigit((unsigned char)*p))
        p++, digits++;
    if (*p == '.') {
        p++;
        while (isdigit((unsigned char)*p))
            p++, digits++;
    }
    if (!digits) {
        if (whole)
            *whole = 0;
        return 0;
    }
    if (*p == 'e' || *p == 'E') {
        const char *q = p + 1;
        if (*q == '+' || *q == '-')
            q++;
        if (isdigit((unsigned char)*q)) {
            while (isdigit((unsigned char)*q))
                q++;
            p = q;
        }
    }
    char *copy = strndup(start, (size_t)(p - start));
    if (!copy)
        no_memory();
    double n = strtod(copy, NULL);
    free(copy);
    if (whole) {
        while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\f' || *p == '\r' || *p == '\v')
            p++;
        *whole = *p == 0;
    }
    return n;
}

/* Input's text: a number if it looks like one, compared as a number. */
static Value strnum(Str *s)
{
    int whole;
    double n = scan_number(s->s, &whole);
    return (Value){whole ? STR | STRNUM : STR, n, s};
}

static double to_num(const Value *v)
{
    if (v->type & (NUM | STRNUM))
        return v->n;
    if (v->type & STR)
        return scan_number(v->s->s, NULL);
    return 0;
}

static int is_integer(double n)
{
    return isfinite(n) && n == floor(n);
}

static Str *format_number(double n, const char *format)
{
    char text[512];
    if (is_integer(n)) {
        if (fabs(n) < 1e18)
            snprintf(text, sizeof text, "%lld", (long long)n);
        else
            snprintf(text, sizeof text, "%.0f", n);
    } else if (isnan(n))
        strcpy(text, signbit(n) ? "-nan" : "+nan");
    else if (isinf(n))
        strcpy(text, n < 0 ? "-inf" : "+inf");
    else
        snprintf(text, sizeof text, format, n);
    return str_of(text);
}

static const char *convfmt(void);
static const char *ofmt(void);

/* A string of the value (a new reference). */
static Str *to_str_with(const Value *v, const char *format)
{
    if (v->type & STR)
        return str_ref(v->s);
    if (v->type & NUM)
        return format_number(v->n, format);
    return str_new("", 0);
}

static Str *to_str(const Value *v)
{
    return to_str_with(v, convfmt());
}

static int truth(const Value *v)
{
    if (v->type & STRNUM)
        return v->n != 0;
    if (v->type & NUM)
        return v->n != 0;
    if (v->type & STR)
        return v->s->length > 0;
    return 0;
}

static int compare(const Value *a, const Value *b)
{
    int a_numeric = a->type & (NUM | STRNUM | UNINIT) && !((a->type & STR) && !(a->type & STRNUM));
    int b_numeric = b->type & (NUM | STRNUM | UNINIT) && !((b->type & STR) && !(b->type & STRNUM));
    if (a_numeric && b_numeric) {
        double x = to_num(a), y = to_num(b);
        return x < y ? -1 : x > y ? 1 : 0;
    }
    Str *x = to_str(a), *y = to_str(b);
    size_t n = x->length < y->length ? x->length : y->length;
    int c = memcmp(x->s, y->s, n);
    if (!c)
        c = x->length < y->length ? -1 : x->length > y->length ? 1 : 0;
    str_unref(x);
    str_unref(y);
    return c;
}

/* ---- Arrays ---- */

typedef struct Entry {
    Str *key;
    Value value;
    struct Entry *next; /* in its bucket */
    struct Entry *after, *before; /* in the order put in */
} Entry;

typedef struct {
    Entry **buckets;
    size_t bucket_count, count;
    Entry *first, *last;
} Array;

static unsigned long hash(const char *s, size_t n)
{
    unsigned long h = 2166136261u;
    for (size_t i = 0; i < n; i++)
        h = (h ^ (unsigned char)s[i]) * 16777619u;
    return h;
}

static Array *array_new(void)
{
    Array *a = grow(NULL, sizeof *a);
    memset(a, 0, sizeof *a);
    a->bucket_count = 16;
    a->buckets = calloc(a->bucket_count, sizeof *a->buckets);
    if (!a->buckets)
        no_memory();
    return a;
}

static Entry *array_find(Array *a, Str *key)
{
    for (Entry *e = a->buckets[hash(key->s, key->length) % a->bucket_count]; e; e = e->next)
        if (e->key->length == key->length && memcmp(e->key->s, key->s, key->length) == 0)
            return e;
    return NULL;
}

static Value *array_get(Array *a, Str *key)
{
    Entry *e = array_find(a, key);
    if (e)
        return &e->value;
    if (a->count >= a->bucket_count) {
        size_t count = a->bucket_count * 4;
        Entry **buckets = calloc(count, sizeof *buckets);
        if (!buckets)
            no_memory();
        for (Entry *f = a->first; f; f = f->after) {
            size_t i = hash(f->key->s, f->key->length) % count;
            f->next = buckets[i];
            buckets[i] = f;
        }
        free(a->buckets);
        a->buckets = buckets;
        a->bucket_count = count;
    }
    e = grow(NULL, sizeof *e);
    e->key = str_ref(key);
    e->value = (Value){UNINIT, 0, NULL};
    size_t i = hash(key->s, key->length) % a->bucket_count;
    e->next = a->buckets[i];
    a->buckets[i] = e;
    e->after = NULL;
    e->before = a->last;
    if (a->last)
        a->last->after = e;
    else
        a->first = e;
    a->last = e;
    a->count++;
    return &e->value;
}

static void array_delete(Array *a, Str *key)
{
    Entry **at = &a->buckets[hash(key->s, key->length) % a->bucket_count];
    for (Entry *e = *at; e; at = &e->next, e = e->next) {
        if (e->key->length != key->length || memcmp(e->key->s, key->s, key->length) != 0)
            continue;
        *at = e->next;
        if (e->before)
            e->before->after = e->after;
        else
            a->first = e->after;
        if (e->after)
            e->after->before = e->before;
        else
            a->last = e->before;
        str_unref(e->key);
        value_free(&e->value);
        free(e);
        a->count--;
        return;
    }
}

static void array_clear(Array *a)
{
    for (Entry *e = a->first, *next; e; e = next) {
        next = e->after;
        str_unref(e->key);
        value_free(&e->value);
        free(e);
    }
    memset(a->buckets, 0, a->bucket_count * sizeof *a->buckets);
    a->first = a->last = NULL;
    a->count = 0;
}

/* ---- Variables ---- */

enum { UNKNOWN, SCALAR, ARRAY };

typedef struct Var {
    int kind;
    Value value;
    Array *array;
    struct Var *alias; /* a parameter: the caller's array, by reference */
    char *name;
} Var;

static Var **globals;
static int global_count;

static int global_index(const char *name)
{
    for (int i = 0; i < global_count; i++)
        if (strcmp(globals[i]->name, name) == 0)
            return i;
    globals = grow(globals, (size_t)(global_count + 1) * sizeof *globals);
    Var *v = grow(NULL, sizeof *v);
    memset(v, 0, sizeof *v);
    v->value.type = UNINIT;
    if (!(v->name = strdup(name)))
        no_memory();
    globals[global_count] = v;
    return global_count++;
}

/* The special variables' places. */
static int v_NR, v_NF, v_FNR, v_FS, v_OFS, v_ORS, v_RS, v_SUBSEP, v_RSTART, v_RLENGTH, v_FILENAME, v_CONVFMT, v_OFMT,
    v_ENVIRON, v_ARGC, v_ARGV;

static void set_global(int index, Value v)
{
    Var *var = globals[index];
    value_free(&var->value);
    var->value = v;
    var->kind = SCALAR;
}

static void set_global_string(int index, const char *s)
{
    set_global(index, string(str_of(s)));
}

static const char *convfmt(void)
{
    Var *v = globals[v_CONVFMT];
    if (v->value.type & STR)
        return v->value.s->s;
    return "%.6g";
}

static const char *ofmt(void)
{
    Var *v = globals[v_OFMT];
    if (v->value.type & STR)
        return v->value.s->s;
    return "%.6g";
}

static Array *array_of(Var *v)
{
    while (v->alias)
        v = v->alias;
    if (v->kind == SCALAR)
        fatal("can't use scalar `%s' as array", v->name ? v->name : "parameter");
    if (v->kind == UNKNOWN) {
        v->kind = ARRAY;
        v->array = array_new();
    }
    return v->array;
}

/* ---- The program: tokens ---- */

enum token {
    T_EOF, T_NEWLINE, T_NUMBER, T_STRING, T_ERE, T_NAME, T_FUNC_NAME, T_BUILTIN,
    T_BEGIN, T_END, T_FUNCTION, T_IF, T_ELSE, T_WHILE, T_FOR, T_DO, T_BREAK, T_CONTINUE, T_NEXT, T_NEXTFILE, T_EXIT,
    T_RETURN, T_DELETE, T_IN, T_GETLINE, T_PRINT, T_PRINTF,
    T_LBRACE, T_RBRACE, T_LPAREN, T_RPAREN, T_LBRACKET, T_RBRACKET, T_SEMICOLON, T_COMMA,
    T_PLUS, T_MINUS, T_STAR, T_SLASH, T_PERCENT, T_CARET, T_NOT, T_GT, T_LT, T_PIPE, T_QUESTION, T_COLON, T_TILDE,
    T_NOMATCH, T_DOLLAR, T_ASSIGN, T_ADD_ASSIGN, T_SUB_ASSIGN, T_MUL_ASSIGN, T_DIV_ASSIGN, T_MOD_ASSIGN, T_POW_ASSIGN,
    T_EQ, T_LE, T_GE, T_NE, T_INCR, T_DECR, T_AND, T_OR, T_APPEND,
};

enum builtin {
    B_LENGTH, B_SUBSTR, B_INDEX, B_SPLIT, B_SUB, B_GSUB, B_MATCH, B_SPRINTF, B_SIN, B_COS, B_ATAN2, B_EXP, B_LOG, B_SQRT,
    B_INT, B_RAND, B_SRAND, B_TOLOWER, B_TOUPPER, B_SYSTEM, B_CLOSE, B_FFLUSH,
};

static const char *builtin_names[] = {"length", "substr", "index", "split", "sub", "gsub", "match", "sprintf", "sin", "cos",
                                      "atan2", "exp", "log", "sqrt", "int", "rand", "srand", "tolower", "toupper", "system",
                                      "close", "fflush"};

typedef struct {
    enum token kind;
    double number;
    Str *text; /* STRING, ERE, NAME, FUNC_NAME */
    int builtin;
    int line;
} Token;

static Token *tokens;
static int token_count, token_at;
static const char *source;
static size_t source_length, source_at;

static void add_token(Token t)
{
    tokens = grow(tokens, (size_t)(token_count + 1) * sizeof *tokens);
    t.line = source_line;
    tokens[token_count++] = t;
}

/* An escape after a backslash in a string or a regular expression's
 * text; `in_regex`: those not for strings are kept, backslash and all. */
static void escape(Buffer *b, int in_regex)
{
    int c = (unsigned char)source[source_at++];
    switch (c) {
    case 'n': buffer_char(b, '\n'); return;
    case 't': buffer_char(b, '\t'); return;
    case 'r': buffer_char(b, '\r'); return;
    case 'a': buffer_char(b, '\a'); return;
    case 'b': buffer_char(b, '\b'); return;
    case 'f': buffer_char(b, '\f'); return;
    case 'v': buffer_char(b, '\v'); return;
    case '"': buffer_char(b, '"'); return;
    case '/': buffer_char(b, '/'); return;
    case '\\':
        if (in_regex)
            buffer_add(b, "\\\\", 2);
        else
            buffer_char(b, '\\');
        return;
    case '\n': source_line++; return;
    }
    if (c >= '0' && c <= '7') {
        int n = c - '0';
        for (int i = 0; i < 2 && source[source_at] >= '0' && source[source_at] <= '7'; i++)
            n = n * 8 + (source[source_at++] - '0');
        buffer_char(b, (char)n);
        return;
    }
    if (in_regex) {
        buffer_char(b, '\\');
        buffer_char(b, (char)c);
    } else
        buffer_char(b, (char)c); /* "\q" is q, as gawk's */
}

/* Escapes in a -v or NAME=VALUE value, as in a string. */
static Str *unescape(const char *s)
{
    const char *saved_source = source;
    size_t saved_at = source_at;
    source = s;
    source_at = 0;
    Buffer b = {0};
    size_t n = strlen(s);
    while (source_at < n) {
        char c = source[source_at++];
        if (c == '\\' && source_at < n)
            escape(&b, 0);
        else
            buffer_char(&b, c);
    }
    source = saved_source;
    source_at = saved_at;
    return buffer_str(&b);
}

static int regex_may_follow(void)
{
    if (!token_count)
        return 1;
    switch (tokens[token_count - 1].kind) {
    case T_NAME: case T_NUMBER: case T_STRING: case T_ERE: case T_BUILTIN: case T_RPAREN: case T_RBRACKET:
    case T_DOLLAR: case T_INCR: case T_DECR:
        return 0;
    default:
        return 1;
    }
}

static void lex(void)
{
    static const struct {
        const char *word;
        enum token kind;
    } keywords[] = {{"BEGIN", T_BEGIN}, {"END", T_END}, {"function", T_FUNCTION}, {"func", T_FUNCTION}, {"if", T_IF},
                    {"else", T_ELSE}, {"while", T_WHILE}, {"for", T_FOR}, {"do", T_DO}, {"break", T_BREAK},
                    {"continue", T_CONTINUE}, {"next", T_NEXT}, {"nextfile", T_NEXTFILE}, {"exit", T_EXIT},
                    {"return", T_RETURN}, {"delete", T_DELETE}, {"in", T_IN}, {"getline", T_GETLINE}, {"print", T_PRINT},
                    {"printf", T_PRINTF}};
    while (source_at < source_length) {
        int c = (unsigned char)source[source_at];
        if (c == ' ' || c == '\t' || c == '\r') {
            source_at++;
            continue;
        }
        if (c == '\\' && source[source_at + 1] == '\n') {
            source_at += 2;
            source_line++;
            continue;
        }
        if (c == '\\' && source[source_at + 1] == '\r' && source[source_at + 2] == '\n') {
            source_at += 3;
            source_line++;
            continue;
        }
        if (c == '#') {
            while (source_at < source_length && source[source_at] != '\n')
                source_at++;
            continue;
        }
        if (c == '\n') {
            source_at++;
            add_token((Token){.kind = T_NEWLINE});
            source_line++;
            continue;
        }
        if (isdigit(c) || (c == '.' && isdigit((unsigned char)source[source_at + 1]))) {
            char *end;
            double n = strtod(source + source_at, &end);
            /* strtod reads hexadecimal and "inf": awk's numbers are decimal. */
            size_t length = 0;
            const char *p = source + source_at;
            while (isdigit((unsigned char)p[length]))
                length++;
            if (p[length] == '.') {
                length++;
                while (isdigit((unsigned char)p[length]))
                    length++;
            }
            if (p[length] == 'e' || p[length] == 'E') {
                size_t q = length + 1;
                if (p[q] == '+' || p[q] == '-')
                    q++;
                if (isdigit((unsigned char)p[q])) {
                    while (isdigit((unsigned char)p[q]))
                        q++;
                    length = q;
                }
            }
            char *copy = strndup(p, length);
            if (!copy)
                no_memory();
            n = strtod(copy, NULL);
            free(copy);
            (void)end;
            source_at += length;
            add_token((Token){.kind = T_NUMBER, .number = n});
            continue;
        }
        if (isalpha(c) || c == '_') {
            size_t start = source_at;
            while (source_at < source_length && (isalnum((unsigned char)source[source_at]) || source[source_at] == '_'))
                source_at++;
            Str *word = str_new(source + start, source_at - start);
            int done = 0;
            for (size_t i = 0; i < sizeof keywords / sizeof *keywords; i++)
                if (strcmp(word->s, keywords[i].word) == 0) {
                    add_token((Token){.kind = keywords[i].kind});
                    done = 1;
                    break;
                }
            for (size_t i = 0; !done && i < sizeof builtin_names / sizeof *builtin_names; i++)
                if (strcmp(word->s, builtin_names[i]) == 0) {
                    add_token((Token){.kind = T_BUILTIN, .builtin = (int)i});
                    done = 1;
                }
            if (done)
                str_unref(word);
            else
                add_token((Token){.kind = source[source_at] == '(' ? T_FUNC_NAME : T_NAME, .text = word});
            continue;
        }
        if (c == '"') {
            source_at++;
            Buffer b = {0};
            for (;;) {
                if (source_at >= source_length || source[source_at] == '\n')
                    fprintf(stderr, "%s: non-terminated string at source line %d\n", program_name, source_line), exit(1);
                char d = source[source_at++];
                if (d == '"')
                    break;
                if (d == '\\' && source_at < source_length)
                    escape(&b, 0);
                else
                    buffer_char(&b, d);
            }
            add_token((Token){.kind = T_STRING, .text = buffer_str(&b)});
            continue;
        }
        if (c == '/' && regex_may_follow()) {
            source_at++;
            Buffer b = {0};
            int in_brackets = 0;
            for (;;) {
                if (source_at >= source_length || source[source_at] == '\n')
                    fprintf(stderr, "%s: non-terminated regular expression at source line %d\n", program_name, source_line), exit(1);
                char d = source[source_at++];
                if (d == '/' && !in_brackets)
                    break;
                if (d == '\\' && source_at < source_length) {
                    escape(&b, 1);
                    continue;
                }
                if (d == '[' && !in_brackets) {
                    in_brackets = 1;
                    buffer_char(&b, d);
                    if (source[source_at] == '^')
                        buffer_char(&b, source[source_at++]);
                    if (source[source_at] == ']')
                        buffer_char(&b, source[source_at++]);
                    continue;
                }
                if (d == '[' && in_brackets && source[source_at] == ':') {
                    /* [:class:] */
                    buffer_char(&b, d);
                    while (source_at < source_length && !(source[source_at] == ':' && source[source_at + 1] == ']'))
                        buffer_char(&b, source[source_at++]);
                    if (source_at < source_length) {
                        buffer_add(&b, ":]", 2);
                        source_at += 2;
                    }
                    continue;
                }
                if (d == ']' && in_brackets)
                    in_brackets = 0;
                buffer_char(&b, d);
            }
            add_token((Token){.kind = T_ERE, .text = buffer_str(&b)});
            continue;
        }
        static const struct {
            const char *text;
            enum token kind;
        } operators[] = {{"+=", T_ADD_ASSIGN}, {"-=", T_SUB_ASSIGN}, {"*=", T_MUL_ASSIGN}, {"/=", T_DIV_ASSIGN},
                         {"%=", T_MOD_ASSIGN}, {"^=", T_POW_ASSIGN}, {"**=", T_POW_ASSIGN}, {"==", T_EQ}, {"<=", T_LE},
                         {">=", T_GE}, {"!=", T_NE}, {"++", T_INCR}, {"--", T_DECR}, {"&&", T_AND}, {"||", T_OR},
                         {">>", T_APPEND}, {"!~", T_NOMATCH}, {"**", T_CARET}, {"{", T_LBRACE}, {"}", T_RBRACE},
                         {"(", T_LPAREN}, {")", T_RPAREN}, {"[", T_LBRACKET}, {"]", T_RBRACKET}, {";", T_SEMICOLON},
                         {",", T_COMMA}, {"+", T_PLUS}, {"-", T_MINUS}, {"*", T_STAR}, {"/", T_SLASH}, {"%", T_PERCENT},
                         {"^", T_CARET}, {"!", T_NOT}, {">", T_GT}, {"<", T_LT}, {"|", T_PIPE}, {"?", T_QUESTION},
                         {":", T_COLON}, {"~", T_TILDE}, {"$", T_DOLLAR}, {"=", T_ASSIGN}};
        int done = 0;
        /* The longest first: "**=" before "**", before "*". */
        for (size_t i = 0; i < sizeof operators / sizeof *operators && !done; i++) {
            size_t n = strlen(operators[i].text);
            if (strncmp(source + source_at, operators[i].text, n) == 0) {
                if (n == 2 && strncmp(source + source_at, "**=", 3) == 0)
                    continue;
                source_at += n;
                add_token((Token){.kind = operators[i].kind});
                done = 1;
            }
        }
        if (!done)
            fprintf(stderr, "%s: syntax error at source line %d: unexpected character '%c'\n", program_name, source_line, c), exit(1);
    }
    add_token((Token){.kind = T_EOF});
}

/* ---- The program: the tree ---- */

enum node_kind {
    N_NUMBER, N_STRING, N_REGEX, N_GLOBAL, N_LOCAL, N_INDEX, N_FIELD, N_ASSIGN, N_COND, N_OR, N_AND, N_IN, N_MATCH,
    N_NOMATCH, N_LT, N_LE, N_NE, N_EQ, N_GT, N_GE, N_CONCAT, N_ADD, N_SUB, N_MUL, N_DIV, N_MOD, N_POW, N_NOT,
    N_NEG, N_PLUS, N_PREINC, N_PREDEC, N_POSTINC, N_POSTDEC, N_CALL, N_BUILTIN, N_GETLINE, N_GETLINE_FILE,
    N_GETLINE_PIPE, N_GROUP, N_LIST,
    /* statements */
    S_BLOCK, S_EXPR, S_PRINT, S_PRINTF, S_IF, S_WHILE, S_DO, S_FOR, S_FOR_IN, S_BREAK, S_CONTINUE, S_NEXT,
    S_NEXTFILE, S_EXIT, S_RETURN, S_DELETE, S_DELETE_ALL,
};

typedef struct Node {
    enum node_kind kind;
    struct Node *a, *b, *c, *d;
    struct Node *next; /* in a list */
    double number;
    Str *text;
    regex_t *re;
    int index; /* a variable's, a function's, a builtin's */
    int op;    /* N_ASSIGN: the token; S_PRINT: the redirection */
    int count; /* arguments */
    int line;
} Node;

static Node *node(enum node_kind kind)
{
    Node *n = grow(NULL, sizeof *n);
    memset(n, 0, sizeof *n);
    n->kind = kind;
    n->line = tokens[token_at < token_count ? token_at : token_count - 1].line;
    return n;
}

typedef struct {
    char *name;
    char **params;
    int param_count;
    Node *body;
    int defined;
} Function;

static Function *functions;
static int function_count;

static int function_index(const char *name)
{
    for (int i = 0; i < function_count; i++)
        if (strcmp(functions[i].name, name) == 0)
            return i;
    functions = grow(functions, (size_t)(function_count + 1) * sizeof *functions);
    memset(&functions[function_count], 0, sizeof *functions);
    if (!(functions[function_count].name = strdup(name)))
        no_memory();
    return function_count++;
}

typedef struct {
    Node *pattern, *end_pattern; /* a range: both */
    Node *action;                /* NULL: print $0 */
    int in_range;
} Rule;

static Rule *rules;
static int rule_count;
static Node **begins, **ends;
static int begin_count, end_count;

static Function *parsing_function; /* its parameters are its locals */
static int parsing_begin_end;      /* T_BEGIN or T_END: in one */
static int in_print;               /* > and | end a print's expression */

static enum token peek_kind(void)
{
    return tokens[token_at].kind;
}

static Token *take_token(void)
{
    return &tokens[token_at++];
}

static void syntax(void)
{
    Token *t = &tokens[token_at];
    fprintf(stderr, "%s: syntax error at source line %d\n", program_name, t->line);
    exit(1);
}

static void expect(enum token kind)
{
    if (peek_kind() != kind)
        syntax();
    token_at++;
}

static void newlines(void)
{
    while (peek_kind() == T_NEWLINE)
        token_at++;
}

static int is_lvalue(Node *n)
{
    return n->kind == N_GLOBAL || n->kind == N_LOCAL || n->kind == N_INDEX || n->kind == N_FIELD;
}

static Node *variable(Str *name)
{
    if (parsing_function)
        for (int i = 0; i < parsing_function->param_count; i++)
            if (strcmp(parsing_function->params[i], name->s) == 0) {
                Node *n = node(N_LOCAL);
                n->index = i;
                return n;
            }
    Node *n = node(N_GLOBAL);
    n->index = global_index(name->s);
    return n;
}

static Node *expression(void);
static Node *ternary(void);
static Node *concatenation(void);
static Node *unary(void);
static Node *primary(void);

/* Expressions separated by commas, newlines allowed after each comma. */
static Node *expression_list(int *count)
{
    Node *first = expression(), *last = first;
    *count = 1;
    while (peek_kind() == T_COMMA) {
        token_at++;
        newlines();
        last->next = expression();
        last = last->next;
        (*count)++;
    }
    return first;
}

static Node *subscripts(int *count)
{
    int saved = in_print;
    in_print = 0;
    expect(T_LBRACKET);
    Node *list = expression_list(count);
    expect(T_RBRACKET);
    in_print = saved;
    return list;
}

static Node *array_name(void)
{
    if (peek_kind() != T_NAME)
        syntax();
    return variable(take_token()->text);
}

/* After getline: a variable to read into, if one is there. */
static Node *getline_target(void)
{
    enum token k = peek_kind();
    if (k != T_NAME && k != T_DOLLAR)
        return NULL;
    Node *n = primary();
    if (!is_lvalue(n))
        syntax();
    return n;
}

static Node *primary(void)
{
    Token *t = &tokens[token_at];
    Node *n;
    switch (t->kind) {
    case T_NUMBER:
        token_at++;
        n = node(N_NUMBER);
        n->number = t->number;
        return n;
    case T_STRING:
        token_at++;
        n = node(N_STRING);
        n->text = t->text;
        return n;
    case T_ERE: {
        token_at++;
        n = node(N_REGEX);
        n->text = t->text;
        n->re = grow(NULL, sizeof *n->re);
        int error = regcomp(n->re, t->text->s, REG_EXTENDED);
        if (error) {
            char why[128];
            regerror(error, n->re, why, sizeof why);
            fatal("regular expression /%s/ at source line %d: %s", t->text->s, t->line, why);
        }
        return n;
    }
    case T_DOLLAR: {
        token_at++;
        n = node(N_FIELD);
        if (peek_kind() == T_INCR || peek_kind() == T_DECR) {
            enum token k = take_token()->kind;
            Node *target = primary();
            if (!is_lvalue(target))
                syntax();
            n->a = node(k == T_INCR ? N_PREINC : N_PREDEC);
            n->a->a = target;
        } else if (peek_kind() == T_MINUS || peek_kind() == T_PLUS || peek_kind() == T_NOT) {
            enum token k = take_token()->kind;
            n->a = node(k == T_MINUS ? N_NEG : k == T_PLUS ? N_PLUS : N_NOT);
            n->a->a = primary();
        } else
            n->a = primary();
        return n;
    }
    case T_INCR: case T_DECR: {
        token_at++;
        n = node(t->kind == T_INCR ? N_PREINC : N_PREDEC);
        n->a = primary();
        if (!is_lvalue(n->a))
            syntax();
        return n;
    }
    case T_MINUS: case T_PLUS: case T_NOT:
        return unary();
    case T_LPAREN: {
        token_at++;
        int saved = in_print, count;
        in_print = 0;
        Node *list = expression_list(&count);
        newlines();
        expect(T_RPAREN);
        in_print = saved;
        if (count > 1) {
            if (peek_kind() == T_IN) {
                token_at++;
                n = node(N_IN);
                n->a = list;
                n->count = count;
                n->b = array_name();
                return n;
            }
            n = node(N_LIST); /* print (a, b) */
            n->a = list;
            n->count = count;
            return n;
        }
        n = node(N_GROUP);
        n->a = list;
        return n;
    }
    case T_NAME:
        token_at++;
        n = variable(t->text);
        if (peek_kind() == T_LBRACKET) {
            Node *index = node(N_INDEX);
            index->a = n;
            index->b = subscripts(&index->count);
            return index;
        }
        return n;
    case T_FUNC_NAME: {
        token_at++;
        n = node(N_CALL);
        n->index = function_index(t->text->s);
        expect(T_LPAREN);
        int saved = in_print;
        in_print = 0;
        newlines();
        if (peek_kind() != T_RPAREN)
            n->a = expression_list(&n->count);
        newlines();
        expect(T_RPAREN);
        in_print = saved;
        return n;
    }
    case T_BUILTIN: {
        token_at++;
        n = node(N_BUILTIN);
        n->index = t->builtin;
        if (peek_kind() == T_LPAREN) {
            token_at++;
            int saved = in_print;
            in_print = 0;
            newlines();
            if (peek_kind() != T_RPAREN)
                n->a = expression_list(&n->count);
            newlines();
            expect(T_RPAREN);
            in_print = saved;
        } else if (t->builtin != B_LENGTH)
            syntax();
        return n;
    }
    case T_GETLINE: {
        token_at++;
        Node *target = getline_target();
        if (peek_kind() == T_LT) {
            token_at++;
            n = node(N_GETLINE_FILE);
            n->a = target;
            n->b = primary();
            return n;
        }
        n = node(N_GETLINE);
        n->a = target;
        return n;
    }
    default:
        syntax();
        return NULL;
    }
}

static Node *postfix(void)
{
    Node *n = primary();
    if ((peek_kind() == T_INCR || peek_kind() == T_DECR) && is_lvalue(n)) {
        Node *p = node(take_token()->kind == T_INCR ? N_POSTINC : N_POSTDEC);
        p->a = n;
        return p;
    }
    return n;
}

static Node *power(void);

/* The right of ^: may have a sign or a !. */
static Node *power_operand(void)
{
    enum token k = peek_kind();
    if (k == T_MINUS || k == T_PLUS || k == T_NOT) {
        token_at++;
        Node *n = node(k == T_MINUS ? N_NEG : k == T_PLUS ? N_PLUS : N_NOT);
        n->a = power_operand();
        return n;
    }
    return power();
}

static Node *power(void)
{
    Node *n = postfix();
    if (peek_kind() == T_CARET) {
        token_at++;
        Node *p = node(N_POW);
        p->a = n;
        p->b = power_operand();
        return p;
    }
    return n;
}

static Node *unary(void)
{
    enum token k = peek_kind();
    if (k == T_NOT || k == T_MINUS || k == T_PLUS) {
        token_at++;
        Node *n = node(k == T_NOT ? N_NOT : k == T_MINUS ? N_NEG : N_PLUS);
        n->a = unary();
        return n;
    }
    return power();
}

static Node *multiplicative(void)
{
    Node *n = unary();
    for (;;) {
        enum token k = peek_kind();
        if (k != T_STAR && k != T_SLASH && k != T_PERCENT)
            return n;
        token_at++;
        Node *m = node(k == T_STAR ? N_MUL : k == T_SLASH ? N_DIV : N_MOD);
        m->a = n;
        m->b = unary();
        n = m;
    }
}

static Node *additive(void)
{
    Node *n = multiplicative();
    for (;;) {
        enum token k = peek_kind();
        if (k != T_PLUS && k != T_MINUS)
            return n;
        token_at++;
        Node *m = node(k == T_PLUS ? N_ADD : N_SUB);
        m->a = n;
        m->b = multiplicative();
        n = m;
    }
}

static int starts_operand(enum token k)
{
    switch (k) {
    case T_NUMBER: case T_STRING: case T_ERE: case T_NAME: case T_FUNC_NAME: case T_BUILTIN: case T_DOLLAR:
    case T_LPAREN: case T_INCR: case T_DECR: case T_NOT: case T_MINUS: case T_PLUS:
        return 1;
    default:
        return 0;
    }
}

static Node *concatenation(void)
{
    Node *n = additive();
    /* A '-' or '+' here was taken by additive(): what is left starts
     * another operand. "getline" too: `"cmd" | getline` is below. */
    while (starts_operand(peek_kind()) && peek_kind() != T_MINUS && peek_kind() != T_PLUS && peek_kind() != T_NOT) {
        Node *c = node(N_CONCAT);
        c->a = n;
        c->b = additive();
        n = c;
    }
    return n;
}

/* "cmd" | getline [var] */
static Node *piped_getline(void)
{
    Node *n = concatenation();
    while (peek_kind() == T_PIPE && tokens[token_at + 1].kind == T_GETLINE) {
        token_at += 2;
        Node *g = node(N_GETLINE_PIPE);
        g->b = n;
        g->a = getline_target();
        n = g;
    }
    return n;
}

static Node *relational(void)
{
    Node *n = piped_getline();
    int compared = 0;
    for (;;) {
        enum token k = peek_kind();
        enum node_kind kind;
        switch (k) {
        case T_LT: kind = N_LT; break;
        case T_LE: kind = N_LE; break;
        case T_NE: kind = N_NE; break;
        case T_EQ: kind = N_EQ; break;
        case T_GT:
            if (in_print)
                return n;
            kind = N_GT;
            break;
        case T_GE: kind = N_GE; break;
        default: return n;
        }
        /* Not associative: a < b < c is wrong, as gawk says. */
        if (compared)
            syntax();
        token_at++;
        Node *r = node(kind);
        r->a = n;
        r->b = piped_getline();
        n = r;
        compared = 1;
    }
}

static Node *matching(void)
{
    Node *n = relational();
    while (peek_kind() == T_TILDE || peek_kind() == T_NOMATCH) {
        Node *m = node(take_token()->kind == T_TILDE ? N_MATCH : N_NOMATCH);
        m->a = n;
        m->b = relational();
        n = m;
    }
    return n;
}

static Node *membership(void)
{
    Node *n = matching();
    while (peek_kind() == T_IN) {
        token_at++;
        Node *m = node(N_IN);
        m->a = n;
        m->count = 1;
        m->b = array_name();
        n = m;
    }
    return n;
}

static Node *conjunction(void)
{
    Node *n = membership();
    while (peek_kind() == T_AND) {
        token_at++;
        newlines();
        Node *m = node(N_AND);
        m->a = n;
        m->b = membership();
        n = m;
    }
    return n;
}

static Node *disjunction(void)
{
    Node *n = conjunction();
    while (peek_kind() == T_OR) {
        token_at++;
        newlines();
        Node *m = node(N_OR);
        m->a = n;
        m->b = conjunction();
        n = m;
    }
    return n;
}

static Node *ternary(void)
{
    Node *n = disjunction();
    if (peek_kind() != T_QUESTION)
        return n;
    token_at++;
    newlines();
    Node *c = node(N_COND);
    c->a = n;
    c->b = expression();
    newlines();
    expect(T_COLON);
    newlines();
    c->c = expression();
    return c;
}

static Node *expression(void)
{
    Node *n = ternary();
    enum token k = peek_kind();
    if ((k == T_ASSIGN || k == T_ADD_ASSIGN || k == T_SUB_ASSIGN || k == T_MUL_ASSIGN || k == T_DIV_ASSIGN ||
         k == T_MOD_ASSIGN || k == T_POW_ASSIGN) &&
        is_lvalue(n)) {
        token_at++;
        newlines();
        Node *a = node(N_ASSIGN);
        a->op = k;
        a->a = n;
        a->b = expression();
        return a;
    }
    /* A /re/ followed by = was lexed as a regular expression: /=/ . */
    return n;
}

static Node *statement(void);

/* The end of a simple statement: ; or a new line, or before } or the end. */
static void end_simple(void)
{
    enum token k = peek_kind();
    if (k == T_SEMICOLON || k == T_NEWLINE)
        token_at++;
    else if (k != T_RBRACE && k != T_EOF)
        syntax();
}

static Node *block(void)
{
    expect(T_LBRACE);
    Node *b = node(S_BLOCK), *last = NULL;
    for (;;) {
        while (peek_kind() == T_NEWLINE || peek_kind() == T_SEMICOLON)
            token_at++;
        if (peek_kind() == T_RBRACE)
            break;
        if (peek_kind() == T_EOF)
            syntax();
        Node *s = statement();
        if (last)
            last->next = s;
        else
            b->a = s;
        last = s;
    }
    token_at++;
    return b;
}

/* if, while and for's body: after newlines; a lone ; is an empty one. */
static Node *body(void)
{
    newlines();
    if (peek_kind() == T_SEMICOLON) {
        token_at++;
        return node(S_BLOCK);
    }
    return statement();
}

static Node *simple_print(void)
{
    enum token k = take_token()->kind;
    Node *n = node(k == T_PRINT ? S_PRINT : S_PRINTF);
    in_print = 1;
    enum token next = peek_kind();
    if (next != T_SEMICOLON && next != T_NEWLINE && next != T_RBRACE && next != T_GT && next != T_APPEND &&
        next != T_PIPE && next != T_EOF) {
        n->a = expression_list(&n->count);
        if (n->count == 1 && n->a->kind == N_LIST) {
            /* print (a, b): the list's values; the list kept in c. */
            n->c = n->a;
            n->count = n->c->count;
            n->a = n->c->a;
        }
    }
    in_print = 0;
    k = peek_kind();
    if (k == T_GT || k == T_APPEND || k == T_PIPE) {
        token_at++;
        n->op = k;
        in_print = 1;
        n->b = concatenation();
        in_print = 0;
    }
    if (n->kind == S_PRINTF && !n->a)
        syntax();
    return n;
}

static Node *simple_statement(void)
{
    enum token k = peek_kind();
    Node *n;
    switch (k) {
    case T_PRINT: case T_PRINTF:
        return simple_print();
    case T_BREAK: token_at++; return node(S_BREAK);
    case T_CONTINUE: token_at++; return node(S_CONTINUE);
    case T_NEXT: case T_NEXTFILE:
        /* Not in BEGIN or END: said before anything runs, as gawk does. */
        if (parsing_begin_end) {
            fprintf(stderr, "%s: `%s' used in %s action at source line %d\n", program_name, k == T_NEXT ? "next" : "nextfile",
                    parsing_begin_end == T_BEGIN ? "BEGIN" : "END", tokens[token_at].line);
            exit(1);
        }
        token_at++;
        return node(k == T_NEXT ? S_NEXT : S_NEXTFILE);
    case T_EXIT:
    case T_RETURN:
        token_at++;
        n = node(k == T_EXIT ? S_EXIT : S_RETURN);
        if (peek_kind() != T_SEMICOLON && peek_kind() != T_NEWLINE && peek_kind() != T_RBRACE && peek_kind() != T_EOF)
            n->a = expression();
        return n;
    case T_DELETE:
        token_at++;
        n = node(S_DELETE);
        n->a = array_name();
        if (peek_kind() == T_LBRACKET)
            n->b = subscripts(&n->count);
        else
            n->kind = S_DELETE_ALL;
        return n;
    default:
        n = node(S_EXPR);
        n->a = expression();
        return n;
    }
}

static Node *statement(void)
{
    Node *n;
    switch (peek_kind()) {
    case T_LBRACE:
        return block();
    case T_IF: {
        token_at++;
        n = node(S_IF);
        expect(T_LPAREN);
        n->a = expression();
        newlines();
        expect(T_RPAREN);
        n->b = body();
        int saved = token_at;
        while (peek_kind() == T_NEWLINE || peek_kind() == T_SEMICOLON)
            token_at++;
        if (peek_kind() == T_ELSE) {
            token_at++;
            n->c = body();
        } else
            token_at = saved;
        return n;
    }
    case T_WHILE:
        token_at++;
        n = node(S_WHILE);
        expect(T_LPAREN);
        n->a = expression();
        newlines();
        expect(T_RPAREN);
        if (peek_kind() == T_SEMICOLON) {
            token_at++;
            n->b = node(S_BLOCK);
            return n;
        }
        n->b = body();
        return n;
    case T_DO:
        token_at++;
        n = node(S_DO);
        n->b = body();
        while (peek_kind() == T_NEWLINE || peek_kind() == T_SEMICOLON)
            token_at++;
        expect(T_WHILE);
        expect(T_LPAREN);
        n->a = expression();
        newlines();
        expect(T_RPAREN);
        end_simple();
        return n;
    case T_FOR:
        token_at++;
        expect(T_LPAREN);
        /* for (NAME in ARRAY) */
        if (peek_kind() == T_NAME && tokens[token_at + 1].kind == T_IN && tokens[token_at + 2].kind == T_NAME &&
            tokens[token_at + 3].kind == T_RPAREN) {
            n = node(S_FOR_IN);
            n->a = variable(take_token()->text);
            token_at++;
            n->b = array_name();
            token_at++;
            n->c = body();
            return n;
        }
        n = node(S_FOR);
        if (peek_kind() != T_SEMICOLON)
            n->a = simple_statement();
        newlines();
        expect(T_SEMICOLON);
        newlines();
        if (peek_kind() != T_SEMICOLON)
            n->b = expression();
        newlines();
        expect(T_SEMICOLON);
        newlines();
        if (peek_kind() != T_RPAREN)
            n->c = simple_statement();
        newlines();
        expect(T_RPAREN);
        n->d = body();
        return n;
    case T_SEMICOLON:
        token_at++;
        return node(S_BLOCK);
    default:
        n = simple_statement();
        end_simple();
        return n;
    }
}

static void parse(void)
{
    for (;;) {
        while (peek_kind() == T_NEWLINE || peek_kind() == T_SEMICOLON)
            token_at++;
        enum token k = peek_kind();
        if (k == T_EOF)
            break;
        if (k == T_BEGIN || k == T_END) {
            token_at++;
            if (peek_kind() != T_LBRACE)
                syntax();
            parsing_begin_end = k;
            Node *b = block();
            parsing_begin_end = 0;
            if (k == T_BEGIN) {
                begins = grow(begins, (size_t)(begin_count + 1) * sizeof *begins);
                begins[begin_count++] = b;
            } else {
                ends = grow(ends, (size_t)(end_count + 1) * sizeof *ends);
                ends[end_count++] = b;
            }
            continue;
        }
        if (k == T_FUNCTION) {
            token_at++;
            if (peek_kind() != T_NAME && peek_kind() != T_FUNC_NAME)
                syntax();
            Token *name = take_token();
            int index = function_index(name->text->s);
            Function *f = &functions[index];
            if (f->defined)
                fatal("function `%s' defined twice", f->name);
            f->defined = 1;
            expect(T_LPAREN);
            newlines();
            while (peek_kind() == T_NAME) {
                f->params = grow(f->params, (size_t)(f->param_count + 1) * sizeof *f->params);
                f->params[f->param_count++] = take_token()->text->s;
                newlines();
                if (peek_kind() != T_COMMA)
                    break;
                token_at++;
                newlines();
            }
            expect(T_RPAREN);
            newlines();
            parsing_function = f;
            f->body = block();
            parsing_function = NULL;
            continue;
        }
        rules = grow(rules, (size_t)(rule_count + 1) * sizeof *rules);
        Rule *r = &rules[rule_count++];
        memset(r, 0, sizeof *r);
        if (k != T_LBRACE) {
            r->pattern = expression();
            if (peek_kind() == T_COMMA) {
                token_at++;
                newlines();
                r->end_pattern = expression();
            }
        }
        if (peek_kind() == T_LBRACE)
            r->action = block();
        else if (peek_kind() != T_NEWLINE && peek_kind() != T_SEMICOLON && peek_kind() != T_EOF)
            syntax();
    }
    for (int i = 0; i < function_count; i++)
        if (!functions[i].defined)
            fatal("function `%s' called but never defined", functions[i].name);
}

/* ---- Fields and records ---- */

static Value *fields; /* [0] is $0 */
static int nf, field_room;
static int fields_valid; /* the fields are $0's, split */
static double nr, fnr;

static void ensure_fields(int n)
{
    if (n + 1 > field_room) {
        int old = field_room;
        field_room = (n + 1) * 2;
        fields = grow(fields, (size_t)field_room * sizeof *fields);
        for (int i = old; i < field_room; i++)
            fields[i] = (Value){UNINIT, 0, NULL};
    }
}

/* Regular expressions made of strings, kept by their text. */
typedef struct {
    Str *text;
    regex_t re;
} Cached;
static Cached *cache;
static int cache_count;

static regex_t *regex_of_text(Str *text)
{
    for (int i = 0; i < cache_count; i++)
        if (cache[i].text->length == text->length && memcmp(cache[i].text->s, text->s, text->length) == 0)
            return &cache[i].re;
    if (cache_count >= 64) {
        /* Many: start again. */
        for (int i = 0; i < cache_count; i++) {
            regfree(&cache[i].re);
            str_unref(cache[i].text);
        }
        cache_count = 0;
    }
    cache = grow(cache, (size_t)(cache_count + 1) * sizeof *cache);
    Cached *c = &cache[cache_count];
    int error = regcomp(&c->re, text->s, REG_EXTENDED);
    if (error) {
        char why[128];
        regerror(error, &c->re, why, sizeof why);
        fatal("regular expression \"%s\": %s", text->s, why);
    }
    c->text = str_ref(text);
    cache_count++;
    return &c->re;
}

static void set_nf_var(void)
{
    set_global(v_NF, number(nf));
}

/* Splits `s` as FS (or `fs`) says, into fields 1... or an array. */
typedef void (*take_piece)(void *to, int n, const char *s, size_t length);

static int split_with(const char *s, size_t length, Str *fs, int paragraph, int is_regex, take_piece take, void *to)
{
    int n = 0;
    if (fs->length == 1 && fs->s[0] == ' ' && !is_regex) {
        size_t i = 0;
        for (;;) {
            while (i < length && (s[i] == ' ' || s[i] == '\t' || s[i] == '\n'))
                i++;
            if (i >= length)
                break;
            size_t start = i;
            while (i < length && !(s[i] == ' ' || s[i] == '\t' || s[i] == '\n'))
                i++;
            take(to, ++n, s + start, i - start);
        }
        return n;
    }
    if (length == 0)
        return 0;
    if (fs->length == 0 && !is_regex) {
        for (size_t i = 0; i < length; i++)
            take(to, ++n, s + i, 1);
        return n;
    }
    if (fs->length == 1 && fs->s[0] != '\\' && !paragraph && !is_regex) {
        char c = fs->s[0];
        size_t start = 0;
        for (size_t i = 0; i <= length; i++)
            if (i == length || s[i] == c) {
                take(to, ++n, s + start, i - start);
                start = i + 1;
            }
        return n;
    }
    /* A regular expression; in paragraph mode, a new line as well. */
    Str *pattern = fs;
    if (paragraph) {
        Buffer b = {0};
        if (fs->length == 1) {
            buffer_add(&b, "[", 1);
            if (fs->s[0] == '\\' || fs->s[0] == ']' || fs->s[0] == '^')
                buffer_add(&b, fs->s[0] == ']' ? "]" : fs->s, 1);
            else
                buffer_add(&b, fs->s, 1);
            buffer_add(&b, "\n]", 2);
            if (fs->s[0] == ']') {
                b.length = 0;
                buffer_add(&b, "[]\n]", 4);
            }
        } else {
            buffer_add(&b, "(", 1);
            buffer_add(&b, fs->s, fs->length);
            buffer_add(&b, ")|\n", 3);
        }
        pattern = buffer_str(&b);
    }
    regex_t *re = regex_of_text(pattern);
    size_t start = 0, at = 0;
    while (at <= length) {
        regmatch_t m;
        if (regexec(re, s + at, 1, &m, at ? REG_NOTBOL : 0) != 0)
            break;
        if (m.rm_eo == m.rm_so) {
            /* An empty separator separates nothing: on. */
            if (at + (size_t)m.rm_so >= length)
                break;
            at += (size_t)m.rm_so + 1;
            continue;
        }
        take(to, ++n, s + start, at + (size_t)m.rm_so - start);
        start = at = at + (size_t)m.rm_eo;
    }
    take(to, ++n, s + start, length - start);
    if (pattern != fs)
        str_unref(pattern);
    return n;
}

static void take_field(void *to, int n, const char *s, size_t length)
{
    (void)to;
    ensure_fields(n);
    value_free(&fields[n]);
    fields[n] = strnum(str_new(s, length));
}

static int paragraph_mode(void)
{
    Var *rs = globals[v_RS];
    return (rs->value.type & STR) && rs->value.s->length == 0;
}

static void split_record(void)
{
    for (int i = 1; i <= nf; i++)
        value_free(&fields[i]);
    Str *fs = to_str(&globals[v_FS]->value);
    Str *record = to_str(&fields[0]);
    nf = split_with(record->s, record->length, fs, paragraph_mode(), 0, take_field, NULL);
    str_unref(fs);
    str_unref(record);
    fields_valid = 1;
    set_nf_var();
}

static void set_record(Str *s)
{
    ensure_fields(0);
    value_free(&fields[0]);
    fields[0] = strnum(s);
    split_record();
}

/* $0 again, of the fields and OFS. */
static void rebuild_record(void)
{
    Buffer b = {0};
    Str *ofs = to_str(&globals[v_OFS]->value);
    for (int i = 1; i <= nf; i++) {
        if (i > 1)
            buffer_add(&b, ofs->s, ofs->length);
        Str *f = to_str_with(&fields[i], convfmt());
        buffer_add(&b, f->s, f->length);
        str_unref(f);
    }
    str_unref(ofs);
    value_free(&fields[0]);
    fields[0] = strnum(buffer_str(&b));
}

static void set_nf(int n)
{
    if (n < 0)
        fatal("NF set to negative value");
    ensure_fields(n);
    for (int i = n + 1; i <= nf; i++)
        value_free(&fields[i]);
    for (int i = nf + 1; i <= n; i++) {
        value_free(&fields[i]);
        fields[i] = string(str_new("", 0));
    }
    nf = n;
    set_nf_var();
    rebuild_record();
}

static Value get_field(int i)
{
    if (i < 0)
        fatal("attempt to access field %d", i);
    ensure_fields(i);
    /* A field not there is "", a string (not a number) as gawk has it. */
    if (i > nf)
        return string(str_new("", 0));
    return value_copy(&fields[i]);
}

static void set_field(int i, Value v)
{
    if (i < 0)
        fatal("attempt to access field %d", i);
    if (i == 0) {
        Str *s = to_str(&v);
        value_free(&v);
        set_record(s);
        return;
    }
    ensure_fields(i);
    if (i > nf) {
        for (int j = nf + 1; j < i; j++) {
            value_free(&fields[j]);
            fields[j] = string(str_new("", 0));
        }
        nf = i;
        set_nf_var();
    }
    value_free(&fields[i]);
    fields[i] = v;
    rebuild_record();
}

/* ---- Input ---- */

/* Reads a record from `f` as RS says; NULL at the end. */
static Str *read_record(FILE *f)
{
    Var *rs = globals[v_RS];
    Str *rs_text = to_str(&rs->value);
    Buffer b = {0};
    int c;
    if (rs_text->length == 0) {
        /* Paragraphs: blank lines separate; new lines first are skipped. */
        while ((c = getc(f)) == '\n')
            ;
        if (c == EOF) {
            str_unref(rs_text);
            return NULL;
        }
        buffer_char(&b, (char)c);
        for (;;) {
            c = getc(f);
            if (c == EOF)
                break;
            if (c == '\n') {
                int d = getc(f);
                if (d == '\n') {
                    while ((d = getc(f)) == '\n')
                        ;
                    if (d != EOF)
                        ungetc(d, f);
                    break;
                }
                if (d == EOF)
                    break;
                buffer_char(&b, '\n');
                ungetc(d, f);
                continue;
            }
            buffer_char(&b, (char)c);
        }
        str_unref(rs_text);
        return buffer_str(&b);
    }
    int separator = (unsigned char)rs_text->s[0];
    str_unref(rs_text);
    int any = 0;
    while ((c = getc(f)) != EOF) {
        any = 1;
        if (c == separator)
            break;
        buffer_char(&b, (char)c);
    }
    if (!any)
        return NULL;
    return buffer_str(&b);
}

/* The main input: ARGV's files in turn. */
static FILE *main_in;
static int argv_at = 1, used_a_file, input_failed;

static void assignment_operand(const char *text);

static int is_assignment(const char *s)
{
    if (!(isalpha((unsigned char)*s) || *s == '_'))
        return 0;
    const char *p = s;
    while (isalnum((unsigned char)*p) || *p == '_')
        p++;
    return *p == '=';
}

/* Opens the next file of ARGV; 0 when there are no more. */
static int next_main_file(void)
{
    for (;;) {
        int argc = (int)to_num(&globals[v_ARGC]->value);
        if (argv_at >= argc) {
            if (used_a_file)
                return 0;
            used_a_file = 1;
            main_in = stdin;
            set_global_string(v_FILENAME, "-"); /* gawk's name for it */
            fnr = 0;
            return 1;
        }
        char number_text[32];
        snprintf(number_text, sizeof number_text, "%d", argv_at++);
        Str *key = str_of(number_text);
        Array *argv = array_of(globals[v_ARGV]);
        Entry *e = array_find(argv, key);
        str_unref(key);
        if (!e)
            continue;
        Str *name = to_str(&e->value);
        if (name->length == 0) {
            str_unref(name);
            continue;
        }
        if (is_assignment(name->s)) {
            assignment_operand(name->s);
            str_unref(name);
            continue;
        }
        used_a_file = 1;
        if (strcmp(name->s, "-") == 0 || strcmp(name->s, "/dev/stdin") == 0)
            main_in = stdin;
        else if (!(main_in = fopen(name->s, "r"))) {
            /* As gawk's: said, and the rest read; the status is 2. */
            fprintf(stderr, "%s: warning: cannot open file `%s' for reading: %s\n", program_name, name->s, strerror(errno));
            str_unref(name);
            input_failed = 1;
            continue;
        }
        set_global(v_FILENAME, string(name));
        fnr = 0;
        return 1;
    }
}

static int main_done;

static void close_main_file(void)
{
    if (main_in && main_in != stdin)
        fclose(main_in);
    main_in = NULL;
}

/* The next record of the main input; NULL at the end of it all. */
static Str *next_main_record(void)
{
    if (main_done)
        return NULL;
    for (;;) {
        if (!main_in && !next_main_file()) {
            main_done = 1;
            return NULL;
        }
        Str *r = read_record(main_in);
        if (r) {
            nr = to_num(&globals[v_NR]->value) + 1;
            fnr = to_num(&globals[v_FNR]->value) + 1;
            set_global(v_NR, number(nr));
            set_global(v_FNR, number(fnr));
            return r;
        }
        close_main_file();
        set_global(v_FNR, number(0));
    }
}

/* ---- Files and pipes opened by the program ---- */

enum stream_kind { OUT_FILE, OUT_PIPE, IN_FILE, IN_PIPE };

typedef struct {
    Str *name;
    enum stream_kind kind;
    FILE *file;
} Stream;

static Stream *streams;
static int stream_count;

static FILE *stream(Str *name, enum stream_kind kind, int append)
{
    for (int i = 0; i < stream_count; i++)
        if (streams[i].kind == kind && streams[i].name->length == name->length && memcmp(streams[i].name->s, name->s, name->length) == 0)
            return streams[i].file;
    FILE *f;
    if (kind == OUT_FILE && (strcmp(name->s, "/dev/stdout") == 0 || strcmp(name->s, "-") == 0))
        return stdout;
    if (kind == OUT_FILE && strcmp(name->s, "/dev/stderr") == 0)
        return stderr;
    if (kind == IN_FILE && (strcmp(name->s, "/dev/stdin") == 0 || strcmp(name->s, "-") == 0))
        return stdin;
    fflush(stdout);
    switch (kind) {
    case OUT_FILE: f = fopen(name->s, append ? "a" : "w"); break;
    case OUT_PIPE: f = popen(name->s, "w"); break;
    case IN_FILE: f = fopen(name->s, "r"); break;
    default: f = popen(name->s, "r"); break;
    }
    if (!f) {
        if (kind == OUT_FILE || kind == OUT_PIPE)
            fatal("can't redirect to `%s' (%s)", name->s, strerror(errno));
        return NULL;
    }
    streams = grow(streams, (size_t)(stream_count + 1) * sizeof *streams);
    streams[stream_count++] = (Stream){str_ref(name), kind, f};
    return f;
}

static int exit_status_of(int how)
{
    if (how == -1)
        return -1;
    if (WIFEXITED(how))
        return WEXITSTATUS(how);
    if (WIFSIGNALED(how))
        return 256 + WTERMSIG(how);
    return how;
}

static int close_stream(int i)
{
    Stream *s = &streams[i];
    int result;
    if (s->kind == OUT_PIPE || s->kind == IN_PIPE)
        result = exit_status_of(pclose(s->file));
    else
        result = fclose(s->file) == 0 ? 0 : -1;
    str_unref(s->name);
    streams[i] = streams[--stream_count];
    return result;
}

static int close_named(Str *name)
{
    int result = -1;
    for (int i = 0; i < stream_count;)
        if (streams[i].name->length == name->length && memcmp(streams[i].name->s, name->s, name->length) == 0) {
            fflush(stdout);
            result = close_stream(i);
        } else
            i++;
    return result;
}

static void close_all(void)
{
    fflush(stdout);
    /* In the order opened, as gawk does. */
    while (stream_count) {
        Stream s = streams[0];
        memmove(streams, streams + 1, (size_t)(stream_count - 1) * sizeof *streams);
        streams[stream_count - 1] = s;
        close_stream(stream_count - 1);
    }
}

/* ---- Running ---- */

/* How a statement ended. */
enum { GO_ON, BROKE, CONTINUED, RETURNED };

static jmp_buf next_record, exiting;
static int exit_code, exit_called, in_end, in_begin;
static Value return_value;

typedef struct Frame {
    Var *locals;
    int count;
} Frame;
static Frame *frame; /* the function running, if one is */
static int depth;

static Value eval(Node *n);
static int exec(Node *n);

static Var *var_of(Node *n)
{
    if (n->kind == N_GLOBAL)
        return globals[n->index];
    if (!frame)
        fatal("internal error: a parameter outside a function");
    return &frame->locals[n->index];
}

/* The subscripts, joined by SUBSEP. */
static Str *subscript(Node *list, int count)
{
    if (count == 1) {
        Value v = eval(list);
        Str *s = to_str(&v);
        value_free(&v);
        return s;
    }
    Buffer b = {0};
    Str *subsep = to_str(&globals[v_SUBSEP]->value);
    int i = 0;
    for (Node *n = list; n; n = n->next, i++) {
        if (i)
            buffer_add(&b, subsep->s, subsep->length);
        Value v = eval(n);
        Str *s = to_str(&v);
        buffer_add(&b, s->s, s->length);
        str_unref(s);
        value_free(&v);
    }
    str_unref(subsep);
    return buffer_str(&b);
}

static Value *scalar_place(Var *v)
{
    if (v->kind == ARRAY || (v->alias && v->alias->kind == ARRAY))
        fatal("attempt to use array `%s' in a scalar context", v->name ? v->name : "parameter");
    v->kind = SCALAR;
    v->alias = NULL;
    return &v->value;
}

static int field_number(Node *n)
{
    Value v = eval(n);
    double d = to_num(&v);
    value_free(&v);
    if (d < 0 || d > 1e8)
        fatal("attempt to access field %g", d);
    return (int)d;
}

/* Assigns to an lvalue; `v` is taken. */
static void assign(Node *target, Value v)
{
    switch (target->kind) {
    case N_GLOBAL: case N_LOCAL: {
        Var *var = var_of(target);
        Value *place = scalar_place(var);
        value_free(place);
        *place = v;
        if (target->kind == N_GLOBAL && target->index == v_NF)
            set_nf((int)to_num(place));
        return;
    }
    case N_INDEX: {
        Array *a = array_of(var_of(target->a));
        Str *key = subscript(target->b, target->count);
        Value *place = array_get(a, key);
        str_unref(key);
        value_free(place);
        *place = v;
        return;
    }
    case N_FIELD:
        set_field(field_number(target->a), v);
        return;
    default:
        fatal("assignment to a value that is not a variable");
    }
}

/* An lvalue's value, as it is now. */
static Value lvalue_value(Node *target)
{
    switch (target->kind) {
    case N_GLOBAL: case N_LOCAL: {
        Var *var = var_of(target);
        return value_copy(scalar_place(var));
    }
    case N_INDEX: {
        Array *a = array_of(var_of(target->a));
        Str *key = subscript(target->b, target->count);
        Value *place = array_get(a, key);
        str_unref(key);
        return value_copy(place);
    }
    case N_FIELD:
        return get_field(field_number(target->a));
    default:
        return eval(target);
    }
}

static regex_t *regex_operand(Node *n)
{
    if (n->kind == N_REGEX)
        return n->re;
    Value v = eval(n);
    Str *s = to_str(&v);
    value_free(&v);
    regex_t *re = regex_of_text(s);
    str_unref(s);
    return re;
}

static int matches(regex_t *re, Str *s)
{
    return regexec(re, s->s, 0, NULL, 0) == 0;
}

/* printf's conversions, applied to the values. */
static Str *format(Str *spec, Node *args)
{
    Buffer out = {0};
    const char *f = spec->s, *end = spec->s + spec->length;
    while (f < end) {
        if (*f != '%') {
            buffer_char(&out, *f++);
            continue;
        }
        if (f[1] == '%') {
            buffer_char(&out, '%');
            f += 2;
            continue;
        }
        /* %[flags][width][.precision]conversion */
        char piece[64];
        size_t p = 0;
        piece[p++] = *f++;
        while (f < end && strchr("-+ #0", *f) && p < 20)
            piece[p++] = *f++;
        int width_star = 0, precision_star = 0, width = 0, precision = -1;
        if (f < end && *f == '*') {
            width_star = 1;
            f++;
        } else
            while (f < end && isdigit((unsigned char)*f) && p < 40)
                piece[p++] = *f++;
        if (f < end && *f == '.') {
            f++;
            if (f < end && *f == '*') {
                precision_star = 1;
                f++;
            } else {
                precision = 0;
                while (f < end && isdigit((unsigned char)*f))
                    precision = precision * 10 + (*f++ - '0');
            }
        }
        while (f < end && strchr("hlLqjzt", *f))
            f++;
        if (f >= end) {
            buffer_add(&out, piece, p);
            break;
        }
        char conversion = *f++;
        /* Too few values: fatal, as gawk's. */
        if (!args && (width_star || precision_star || strchr("cdiouxXeEfFgGs", conversion)))
            fatal("fatal: not enough arguments to satisfy format string `%s'", spec->s);
        if (width_star) {
            Value v = args ? eval(args) : (Value){UNINIT, 0, NULL};
            if (args)
                args = args->next;
            width = (int)to_num(&v);
            value_free(&v);
            p += (size_t)snprintf(piece + p, sizeof piece - p, "%d", width);
        }
        if (precision_star) {
            Value v = args ? eval(args) : (Value){UNINIT, 0, NULL};
            if (args)
                args = args->next;
            precision = (int)to_num(&v);
            value_free(&v);
        }
        if (precision >= 0)
            p += (size_t)snprintf(piece + p, sizeof piece - p, ".%d", precision);
        if (!strchr("cdiouxXeEfFgGs", conversion)) {
            /* Not a conversion: as it is. */
            buffer_add(&out, piece, p);
            buffer_char(&out, conversion);
            continue;
        }
        Value v = args ? eval(args) : (Value){UNINIT, 0, NULL};
        if (args)
            args = args->next;
        char *text = NULL;
        int length = 0;
        switch (conversion) {
        case 'd': case 'i': {
            double d = to_num(&v);
            if (isnan(d) || isinf(d) || fabs(d) >= 9.2e18) {
                /* As gawk: a number too big is printed as %.0f would. */
                piece[p++] = '.';
                piece[p++] = '0';
                piece[p++] = 'f';
                piece[p] = 0;
                length = snprintf(NULL, 0, piece, d);
                text = grow(NULL, (size_t)length + 1);
                snprintf(text, (size_t)length + 1, piece, d);
                break;
            }
            piece[p++] = 'l';
            piece[p++] = 'l';
            piece[p++] = 'd';
            piece[p] = 0;
            long long n = (long long)d;
            length = snprintf(NULL, 0, piece, n);
            text = grow(NULL, (size_t)length + 1);
            snprintf(text, (size_t)length + 1, piece, n);
            break;
        }
        case 'o': case 'u': case 'x': case 'X': {
            double d = to_num(&v);
            piece[p++] = 'l';
            piece[p++] = 'l';
            piece[p++] = conversion;
            piece[p] = 0;
            unsigned long long n = d < 0 ? (unsigned long long)(long long)d : (unsigned long long)d;
            length = snprintf(NULL, 0, piece, n);
            text = grow(NULL, (size_t)length + 1);
            snprintf(text, (size_t)length + 1, piece, n);
            break;
        }
        case 'e': case 'E': case 'f': case 'F': case 'g': case 'G': {
            double d = to_num(&v);
            piece[p++] = conversion;
            piece[p] = 0;
            length = snprintf(NULL, 0, piece, d);
            text = grow(NULL, (size_t)length + 1);
            snprintf(text, (size_t)length + 1, piece, d);
            break;
        }
        case 'c': {
            /* An empty string's is a NUL, as gawk's. */
            char c[2] = {0, 0};
            size_t clen = 1;
            /* A number - and input that looks like one, and nothing - is
             * the character of that code, as gawk's. */
            if (!(v.type & STR) || (v.type & STRNUM))
                c[0] = (char)(int)to_num(&v);
            else {
                Str *s = to_str(&v);
                if (s->length)
                    c[0] = s->s[0];
                str_unref(s);
            }
            piece[p++] = 's';
            piece[p] = 0;
            /* %c of a NUL: one byte, padded. */
            if (clen == 1 && c[0] == 0) {
                int pad = 0;
                const char *q = piece + 1;
                int left = 0;
                while (*q && strchr("-+ #0", *q))
                    left |= *q++ == '-';
                pad = atoi(q) - 1;
                if (!left)
                    for (int i = 0; i < pad; i++)
                        buffer_char(&out, ' ');
                buffer_char(&out, 0);
                if (left)
                    for (int i = 0; i < pad; i++)
                        buffer_char(&out, ' ');
                value_free(&v);
                continue;
            }
            length = snprintf(NULL, 0, piece, c);
            text = grow(NULL, (size_t)length + 1);
            snprintf(text, (size_t)length + 1, piece, c);
            break;
        }
        default: { /* s */
            Str *s = to_str(&v);
            piece[p++] = 's';
            piece[p] = 0;
            length = snprintf(NULL, 0, piece, s->s);
            text = grow(NULL, (size_t)length + 1);
            snprintf(text, (size_t)length + 1, piece, s->s);
            str_unref(s);
            break;
        }
        }
        value_free(&v);
        buffer_add(&out, text, (size_t)length);
        free(text);
    }
    return buffer_str(&out);
}

/* sub and gsub: returns how many were replaced. */
static int substitute(regex_t *re, Str *replacement, Node *target, int global)
{
    Value old = target ? lvalue_value(target) : get_field(0);
    Str *s = to_str(&old);
    value_free(&old);
    Buffer out = {0};
    size_t length = s->length, at = 0;
    long previous_end = -1;
    int count = 0;
    buffer_add(&out, "", 0);
    while (at <= length) {
        regmatch_t m;
        if (regexec(re, s->s + at, 1, &m, at ? REG_NOTBOL : 0) != 0)
            break;
        size_t start = at + (size_t)m.rm_so, end = at + (size_t)m.rm_eo;
        if (start == end && (long)start == previous_end) {
            if (start >= length)
                break;
            buffer_add(&out, s->s + at, start - at + 1);
            at = start + 1;
            continue;
        }
        buffer_add(&out, s->s + at, start - at);
        /* & is what matched; \& is &; \\ is \ . */
        for (size_t i = 0; i < replacement->length; i++) {
            char c = replacement->s[i];
            if (c == '\\' && i + 1 < replacement->length && (replacement->s[i + 1] == '&' || replacement->s[i + 1] == '\\')) {
                buffer_char(&out, replacement->s[++i]);
                continue;
            }
            if (c == '&')
                buffer_add(&out, s->s + start, end - start);
            else
                buffer_char(&out, c);
        }
        count++;
        previous_end = (long)end;
        if (start == end) {
            if (start < length)
                buffer_char(&out, s->s[start]);
            at = start + 1;
        } else
            at = end;
        if (!global)
            break;
    }
    if (count) {
        if (at < length)
            buffer_add(&out, s->s + at, length - at);
        Value v = string(buffer_str(&out));
        if (target)
            assign(target, v);
        else
            set_field(0, v);
    } else {
        free(out.s);
        /* A field past NF is made, matched or not, as gawk's does. */
        if (target && target->kind == N_FIELD) {
            int i = field_number(target->a);
            if (i > nf)
                set_field(i, string(str_new("", 0)));
        }
    }
    str_unref(s);
    return count;
}

static unsigned long seed, previous_seed;

static double arg_num(Node *n)
{
    Value v = eval(n);
    double d = to_num(&v);
    value_free(&v);
    return d;
}

static Str *arg_str(Node *n)
{
    Value v = eval(n);
    Str *s = to_str(&v);
    value_free(&v);
    return s;
}

static void take_element(void *to, int n, const char *text, size_t length);

static Value call_builtin(Node *n)
{
    Node *a = n->a;
    int count = n->count;
    Value result = number(0);
    switch (n->index) {
    case B_LENGTH: {
        if (count == 0) {
            Value v = get_field(0);
            Str *s = to_str(&v);
            value_free(&v);
            result = number((double)s->length);
            str_unref(s);
            break;
        }
        if (a->kind == N_GLOBAL || a->kind == N_LOCAL) {
            Var *v = var_of(a);
            while (v->alias && v->kind == UNKNOWN)
                v = v->alias;
            if (v->kind == ARRAY) {
                result = number((double)v->array->count);
                break;
            }
        }
        Str *s = arg_str(a);
        result = number((double)s->length);
        str_unref(s);
        break;
    }
    case B_SUBSTR: {
        /* As gawk's: the start and the length truncated, a start before
         * the first character taken as the first. */
        Str *s = arg_str(a);
        double start = trunc(arg_num(a->next)), length = (double)s->length;
        double want = count >= 3 ? trunc(arg_num(a->next->next)) : length;
        if (isnan(start) || start < 1)
            start = 1;
        if (isnan(want) || want < 0)
            want = 0;
        double stop = start + want; /* one after the last */
        if (stop > length + 1)
            stop = length + 1;
        if (stop <= start)
            result = string(str_new("", 0));
        else
            result = string(str_new(s->s + (size_t)start - 1, (size_t)(stop - start)));
        str_unref(s);
        break;
    }
    case B_INDEX: {
        Str *s = arg_str(a), *t = arg_str(a->next);
        size_t at = 0;
        int found = 0;
        if (t->length == 0)
            found = 1; /* gawk's: "" is found at the start */
        else
            for (; at + t->length <= s->length; at++)
                if (memcmp(s->s + at, t->s, t->length) == 0) {
                    found = 1;
                    break;
                }
        result = number(found ? (double)at + 1 : 0);
        str_unref(s);
        str_unref(t);
        break;
    }
    case B_SPLIT: {
        Str *s = arg_str(a);
        if (a->next->kind != N_GLOBAL && a->next->kind != N_LOCAL)
            fatal("split: second argument is not an array");
        Array *array = array_of(var_of(a->next));
        Str *fs;
        int paragraph = 0, is_regex = 0;
        if (count >= 3) {
            Node *third = a->next->next;
            if (third->kind == N_REGEX) {
                fs = str_ref(third->text);
                is_regex = 1;
            } else
                fs = arg_str(third);
        } else {
            fs = to_str(&globals[v_FS]->value);
            paragraph = paragraph_mode();
        }
        /* s may be an element of the array: kept while it is cleared. */
        array_clear(array);
        int pieces = split_with(s->s, s->length, fs, paragraph, is_regex, take_element, &array);
        result = number(pieces);
        str_unref(s);
        str_unref(fs);
        break;
    }
    case B_SUB: case B_GSUB: {
        regex_t *re = regex_operand(a);
        Str *replacement = arg_str(a->next);
        Node *target = count >= 3 ? a->next->next : NULL;
        if (target && target->kind == N_GROUP)
            target = target->a;
        if (target && !is_lvalue(target)) {
            /* gawk: a value that is not a variable is used, and lost. */
            Value v = eval(target);
            Str *t = to_str(&v);
            value_free(&v);
            regmatch_t m;
            int matched = regexec(re, t->s, 1, &m, 0) == 0;
            str_unref(t);
            str_unref(replacement);
            result = number(matched);
            break;
        }
        result = number(substitute(re, replacement, target, n->index == B_GSUB));
        str_unref(replacement);
        break;
    }
    case B_MATCH: {
        Str *s = arg_str(a);
        regex_t *re = regex_operand(a->next);
        regmatch_t m;
        if (regexec(re, s->s, 1, &m, 0) == 0) {
            set_global(v_RSTART, number((double)m.rm_so + 1));
            set_global(v_RLENGTH, number((double)(m.rm_eo - m.rm_so)));
            result = number((double)m.rm_so + 1);
        } else {
            set_global(v_RSTART, number(0));
            set_global(v_RLENGTH, number(-1));
            result = number(0);
        }
        str_unref(s);
        break;
    }
    case B_SPRINTF: {
        if (!count)
            fatal("sprintf: no format");
        Str *spec = arg_str(a);
        result = string(format(spec, a->next));
        str_unref(spec);
        break;
    }
    case B_SIN: result = number(sin(arg_num(a))); break;
    case B_COS: result = number(cos(arg_num(a))); break;
    case B_ATAN2: {
        double y = arg_num(a), x = arg_num(a->next);
        result = number(atan2(y, x));
        break;
    }
    case B_EXP: result = number(exp(arg_num(a))); break;
    case B_LOG: result = number(log(arg_num(a))); break;
    case B_SQRT: result = number(sqrt(arg_num(a))); break;
    case B_INT: result = number(trunc(arg_num(a))); break;
    case B_RAND: result = number((double)rand() / ((double)RAND_MAX + 1)); break;
    case B_SRAND: {
        previous_seed = seed;
        seed = count ? (unsigned long)arg_num(a) : (unsigned long)time(NULL);
        srand((unsigned)seed);
        result = number((double)previous_seed);
        break;
    }
    case B_TOLOWER: case B_TOUPPER: {
        Str *s = arg_str(a);
        Str *t = str_new(s->s, s->length);
        for (size_t i = 0; i < t->length; i++)
            t->s[i] = (char)(n->index == B_TOLOWER ? tolower((unsigned char)t->s[i]) : toupper((unsigned char)t->s[i]));
        str_unref(s);
        result = string(t);
        break;
    }
    case B_SYSTEM: {
        Str *command = arg_str(a);
        fflush(stdout);
        for (int i = 0; i < stream_count; i++)
            if (streams[i].kind == OUT_FILE || streams[i].kind == OUT_PIPE)
                fflush(streams[i].file);
        int how = system(command->s);
        str_unref(command);
        result = number(exit_status_of(how));
        break;
    }
    case B_CLOSE: {
        Str *name = arg_str(a);
        result = number(close_named(name));
        str_unref(name);
        break;
    }
    case B_FFLUSH:
        fflush(stdout);
        for (int i = 0; i < stream_count; i++)
            if (streams[i].kind == OUT_FILE || streams[i].kind == OUT_PIPE)
                fflush(streams[i].file);
        result = number(0);
        break;
    }
    return result;
}

static void take_element(void *to, int n, const char *text, size_t length)
{
    Array *a = *(Array **)to;
    char key[32];
    snprintf(key, sizeof key, "%d", n);
    Str *k = str_of(key);
    Value *place = array_get(a, k);
    str_unref(k);
    value_free(place);
    *place = strnum(str_new(text, length));
}

static Value call_function(Node *n)
{
    Function *f = &functions[n->index];
    if (n->count > f->param_count)
        fatal("function `%s' called with %d arguments, accepts only %d", f->name, n->count, f->param_count);
    if (++depth > 10000)
        fatal("function calls nested too deeply");
    Frame *new_frame = grow(NULL, sizeof *new_frame);
    new_frame->count = f->param_count;
    new_frame->locals = calloc((size_t)f->param_count + 1, sizeof *new_frame->locals);
    if (!new_frame->locals)
        no_memory();
    Node *arg = n->a;
    for (int i = 0; i < f->param_count; i++) {
        Var *local = &new_frame->locals[i];
        local->value.type = UNINIT;
        local->name = f->params[i];
        if (!arg)
            continue;
        if (arg->kind == N_GLOBAL || arg->kind == N_LOCAL) {
            Var *from = var_of(arg);
            while (from->alias)
                from = from->alias;
            if (from->kind == ARRAY || from->kind == UNKNOWN) {
                /* An array, or not yet known: by reference. */
                local->alias = from;
                local->value = value_copy(&from->value);
                arg = arg->next;
                continue;
            }
        }
        local->kind = SCALAR;
        local->value = eval(arg);
        arg = arg->next;
    }
    Frame *saved = frame;
    frame = new_frame;
    return_value = (Value){UNINIT, 0, NULL};
    exec(f->body);
    Value result = return_value;
    return_value = (Value){UNINIT, 0, NULL};
    frame = saved;
    for (int i = 0; i < new_frame->count; i++) {
        Var *local = &new_frame->locals[i];
        value_free(&local->value);
        if (!local->alias && local->kind == ARRAY) {
            array_clear(local->array);
            free(local->array->buckets);
            free(local->array);
        }
    }
    free(new_frame->locals);
    free(new_frame);
    depth--;
    return result;
}

/* getline's reading into its target, or $0. `counts`: NR and FNR go on. */
static void got_line(Node *target, Str *line, int counts)
{
    if (counts) {
        nr = to_num(&globals[v_NR]->value) + 1;
        set_global(v_NR, number(nr));
    }
    if (target)
        assign(target, strnum(line));
    else
        set_record(line);
}

static Value increment(Node *target, double by, int post)
{
    Value old = lvalue_value(target);
    double d = to_num(&old);
    value_free(&old);
    assign(target, number(d + by));
    return number(post ? d : d + by);
}

static Value eval(Node *n)
{
    switch (n->kind) {
    case N_NUMBER: return number(n->number);
    case N_STRING: return string(str_ref(n->text));
    case N_REGEX: {
        Value v = get_field(0);
        Str *s = to_str(&v);
        value_free(&v);
        int yes = matches(n->re, s);
        str_unref(s);
        return number(yes);
    }
    case N_GLOBAL: case N_LOCAL: {
        Var *v = var_of(n);
        if (v->kind == ARRAY || (v->alias && v->alias->kind == ARRAY))
            fatal("attempt to use array `%s' in a scalar context", v->name ? v->name : "parameter");
        return value_copy(&v->value);
    }
    case N_INDEX: return lvalue_value(n);
    case N_FIELD: return get_field(field_number(n->a));
    case N_GROUP: return eval(n->a);
    case N_LIST: return eval(n->a);
    case N_ASSIGN: {
        Value right = eval(n->b);
        if (n->op != T_ASSIGN) {
            Value left = lvalue_value(n->a);
            double x = to_num(&left), y = to_num(&right), z = 0;
            value_free(&left);
            value_free(&right);
            switch (n->op) {
            case T_ADD_ASSIGN: z = x + y; break;
            case T_SUB_ASSIGN: z = x - y; break;
            case T_MUL_ASSIGN: z = x * y; break;
            case T_DIV_ASSIGN:
                if (y == 0)
                    fatal("division by zero in /=");
                z = x / y;
                break;
            case T_MOD_ASSIGN:
                if (y == 0)
                    fatal("division by zero in %%=");
                z = fmod(x, y);
                break;
            default: z = pow(x, y); break;
            }
            right = number(z);
        }
        /* A STRNUM assigned stays one; an uninitialised one is copied as is. */
        Value kept = value_copy(&right);
        assign(n->a, right);
        return kept;
    }
    case N_COND: {
        Value c = eval(n->a);
        int yes = truth(&c);
        value_free(&c);
        return eval(yes ? n->b : n->c);
    }
    case N_OR: case N_AND: {
        Value a = eval(n->a);
        int yes = truth(&a);
        value_free(&a);
        if (n->kind == N_OR ? yes : !yes)
            return number(yes);
        Value b = eval(n->b);
        yes = truth(&b);
        value_free(&b);
        return number(yes);
    }
    case N_IN: {
        Str *key = subscript(n->a, n->count);
        Array *a = array_of(var_of(n->b));
        int yes = array_find(a, key) != NULL;
        str_unref(key);
        return number(yes);
    }
    case N_MATCH: case N_NOMATCH: {
        Value v = eval(n->a);
        Str *s = to_str(&v);
        value_free(&v);
        regex_t *re = regex_operand(n->b);
        int yes = matches(re, s);
        str_unref(s);
        return number(n->kind == N_MATCH ? yes : !yes);
    }
    case N_LT: case N_LE: case N_NE: case N_EQ: case N_GT: case N_GE: {
        Value a = eval(n->a), b = eval(n->b);
        int c = compare(&a, &b);
        value_free(&a);
        value_free(&b);
        switch (n->kind) {
        case N_LT: return number(c < 0);
        case N_LE: return number(c <= 0);
        case N_NE: return number(c != 0);
        case N_EQ: return number(c == 0);
        case N_GT: return number(c > 0);
        default: return number(c >= 0);
        }
    }
    case N_CONCAT: {
        Value a = eval(n->a), b = eval(n->b);
        Str *x = to_str(&a), *y = to_str(&b);
        value_free(&a);
        value_free(&b);
        Str *z = str_new(NULL, 0);
        z = grow(z, sizeof *z + x->length + y->length + 1);
        memcpy(z->s, x->s, x->length);
        memcpy(z->s + x->length, y->s, y->length);
        z->length = x->length + y->length;
        z->s[z->length] = 0;
        str_unref(x);
        str_unref(y);
        return string(z);
    }
    case N_ADD: case N_SUB: case N_MUL: case N_DIV: case N_MOD: case N_POW: {
        Value a = eval(n->a), b = eval(n->b);
        double x = to_num(&a), y = to_num(&b);
        value_free(&a);
        value_free(&b);
        switch (n->kind) {
        case N_ADD: return number(x + y);
        case N_SUB: return number(x - y);
        case N_MUL: return number(x * y);
        case N_DIV:
            if (y == 0)
                fatal("division by zero");
            return number(x / y);
        case N_MOD:
            if (y == 0)
                fatal("division by zero in %%");
            return number(fmod(x, y));
        default: return number(pow(x, y));
        }
    }
    case N_NOT: {
        Value v = eval(n->a);
        int yes = truth(&v);
        value_free(&v);
        return number(!yes);
    }
    case N_NEG: case N_PLUS: {
        Value v = eval(n->a);
        double d = to_num(&v);
        value_free(&v);
        return number(n->kind == N_NEG ? -d : d);
    }
    case N_PREINC: return increment(n->a, 1, 0);
    case N_PREDEC: return increment(n->a, -1, 0);
    case N_POSTINC: return increment(n->a, 1, 1);
    case N_POSTDEC: return increment(n->a, -1, 1);
    case N_CALL: return call_function(n);
    case N_BUILTIN: return call_builtin(n);
    case N_GETLINE: {
        if (in_end && main_done)
            return number(0);
        Str *line = next_main_record();
        if (!line)
            return number(0);
        /* next_main_record counted NR and FNR. */
        if (n->a)
            assign(n->a, strnum(line));
        else
            set_record(line);
        return number(1);
    }
    case N_GETLINE_FILE: case N_GETLINE_PIPE: {
        Value v = eval(n->b);
        Str *name = to_str(&v);
        value_free(&v);
        FILE *f = stream(name, n->kind == N_GETLINE_FILE ? IN_FILE : IN_PIPE, 0);
        str_unref(name);
        if (!f)
            return number(-1);
        Str *line = read_record(f);
        if (!line)
            return number(0);
        got_line(n->a, line, 0); /* NR as it was: gawk's, for both */
        return number(1);
    }
    default:
        fatal("internal error: node %d", n->kind);
        return number(0);
    }
}

static void print_to(Node *n, Str *text)
{
    FILE *out = stdout;
    if (n->op) {
        Value v = eval(n->b);
        Str *name = to_str(&v);
        value_free(&v);
        out = stream(name, n->op == T_PIPE ? OUT_PIPE : OUT_FILE, n->op == T_APPEND);
        str_unref(name);
    }
    fwrite(text->s, 1, text->length, out);
    if (out == stderr)
        fflush(stderr);
}

static int exec_list(Node *n)
{
    for (; n; n = n->next) {
        int how = exec(n);
        if (how != GO_ON)
            return how;
    }
    return GO_ON;
}

static int exec(Node *n)
{
    switch (n->kind) {
    case S_BLOCK:
        return exec_list(n->a);
    case S_EXPR: {
        Value v = eval(n->a);
        value_free(&v);
        return GO_ON;
    }
    case S_PRINT: {
        Buffer b = {0};
        Str *ofs = to_str(&globals[v_OFS]->value), *ors = to_str(&globals[v_ORS]->value);
        if (!n->a) {
            Value v = get_field(0);
            Str *s = to_str(&v);
            value_free(&v);
            buffer_add(&b, s->s, s->length);
            str_unref(s);
        }
        int i = 0;
        for (Node *a = n->a; a; a = a->next, i++) {
            if (i)
                buffer_add(&b, ofs->s, ofs->length);
            Value v = eval(a);
            Str *s = to_str_with(&v, ofmt());
            value_free(&v);
            buffer_add(&b, s->s, s->length);
            str_unref(s);
        }
        buffer_add(&b, ors->s, ors->length);
        str_unref(ofs);
        str_unref(ors);
        Str *text = buffer_str(&b);
        print_to(n, text);
        str_unref(text);
        return GO_ON;
    }
    case S_PRINTF: {
        Value v = eval(n->a);
        Str *spec = to_str(&v);
        value_free(&v);
        Str *text = format(spec, n->a->next);
        str_unref(spec);
        print_to(n, text);
        str_unref(text);
        return GO_ON;
    }
    case S_IF: {
        Value v = eval(n->a);
        int yes = truth(&v);
        value_free(&v);
        if (yes)
            return exec(n->b);
        return n->c ? exec(n->c) : GO_ON;
    }
    case S_WHILE:
        for (;;) {
            Value v = eval(n->a);
            int yes = truth(&v);
            value_free(&v);
            if (!yes)
                return GO_ON;
            int how = exec(n->b);
            if (how == BROKE)
                return GO_ON;
            if (how == RETURNED)
                return how;
        }
    case S_DO:
        for (;;) {
            int how = exec(n->b);
            if (how == BROKE)
                return GO_ON;
            if (how == RETURNED)
                return how;
            Value v = eval(n->a);
            int yes = truth(&v);
            value_free(&v);
            if (!yes)
                return GO_ON;
        }
    case S_FOR:
        if (n->a)
            exec(n->a);
        for (;;) {
            if (n->b) {
                Value v = eval(n->b);
                int yes = truth(&v);
                value_free(&v);
                if (!yes)
                    return GO_ON;
            }
            int how = exec(n->d);
            if (how == BROKE)
                return GO_ON;
            if (how == RETURNED)
                return how;
            if (n->c)
                exec(n->c);
        }
    case S_FOR_IN: {
        Array *a = array_of(var_of(n->b));
        /* The keys as they are now: the body may change the array. */
        size_t count = a->count, i = 0;
        Str **keys = grow(NULL, (count + 1) * sizeof *keys);
        for (Entry *e = a->first; e; e = e->after)
            keys[i++] = str_ref(e->key);
        int how = GO_ON;
        for (i = 0; i < count; i++) {
            if (!array_find(a, keys[i]))
                continue;
            assign(n->a, strnum(str_ref(keys[i])));
            how = exec(n->c);
            if (how == BROKE) {
                how = GO_ON;
                break;
            }
            if (how == RETURNED)
                break;
            how = GO_ON;
        }
        for (i = 0; i < count; i++)
            str_unref(keys[i]);
        free(keys);
        return how;
    }
    case S_BREAK: return BROKE;
    case S_CONTINUE: return CONTINUED;
    case S_NEXT:
        if (in_begin || in_end)
            fatal("`next' used in %s action", in_begin ? "BEGIN" : "END");
        longjmp(next_record, 1);
    case S_NEXTFILE:
        if (in_begin || in_end)
            fatal("`nextfile' used in %s action", in_begin ? "BEGIN" : "END");
        close_main_file();
        set_global(v_FNR, number(0));
        longjmp(next_record, 1);
    case S_EXIT:
        exit_called = 1;
        if (n->a) {
            Value v = eval(n->a);
            exit_code = (int)to_num(&v);
            value_free(&v);
        }
        longjmp(exiting, 1);
    case S_RETURN:
        value_free(&return_value);
        return_value = n->a ? eval(n->a) : (Value){UNINIT, 0, NULL};
        return RETURNED;
    case S_DELETE: {
        Array *a = array_of(var_of(n->a));
        Str *key = subscript(n->b, n->count);
        array_delete(a, key);
        str_unref(key);
        return GO_ON;
    }
    case S_DELETE_ALL:
        array_clear(array_of(var_of(n->a)));
        return GO_ON;
    default: {
        Value v = eval(n);
        value_free(&v);
        return GO_ON;
    }
    }
}

/* "while" and "for" take CONTINUED as going on: exec's loops see it as
 * the body's end. (A CONTINUED outside a loop ends the action.) */

static void assignment_operand(const char *text)
{
    const char *equals = strchr(text, '=');
    char *name = strndup(text, (size_t)(equals - text));
    if (!name)
        no_memory();
    int index = global_index(name);
    free(name);
    set_global(index, strnum(unescape(equals + 1)));
    if (index == v_NF)
        set_nf((int)to_num(&globals[index]->value));
}

static int pattern_true(Node *p)
{
    Value v = eval(p);
    int yes = truth(&v);
    value_free(&v);
    return yes;
}

static void run_rules(void)
{
    for (int i = 0; i < rule_count; i++) {
        Rule *r = &rules[i];
        int chosen;
        if (!r->pattern)
            chosen = 1;
        else if (!r->end_pattern)
            chosen = pattern_true(r->pattern);
        else if (r->in_range) {
            chosen = 1;
            if (pattern_true(r->end_pattern))
                r->in_range = 0;
        } else if (pattern_true(r->pattern)) {
            chosen = 1;
            r->in_range = !pattern_true(r->end_pattern);
        } else
            chosen = 0;
        if (!chosen)
            continue;
        if (r->action)
            exec(r->action);
        else {
            Value v = get_field(0);
            Str *s = to_str(&v);
            value_free(&v);
            Str *ors = to_str(&globals[v_ORS]->value);
            fwrite(s->s, 1, s->length, stdout);
            fwrite(ors->s, 1, ors->length, stdout);
            str_unref(s);
            str_unref(ors);
        }
    }
}

static void finish(void)
{
    close_all();
    fflush(stdout);
    exit(exit_code == 0 && input_failed && !exit_called ? 2 : exit_code);
}

int main(int argc, char **argv)
{
    /* The special variables. */
    v_NR = global_index("NR");
    v_NF = global_index("NF");
    v_FNR = global_index("FNR");
    v_FS = global_index("FS");
    v_OFS = global_index("OFS");
    v_ORS = global_index("ORS");
    v_RS = global_index("RS");
    v_SUBSEP = global_index("SUBSEP");
    v_RSTART = global_index("RSTART");
    v_RLENGTH = global_index("RLENGTH");
    v_FILENAME = global_index("FILENAME");
    v_CONVFMT = global_index("CONVFMT");
    v_OFMT = global_index("OFMT");
    v_ENVIRON = global_index("ENVIRON");
    v_ARGC = global_index("ARGC");
    v_ARGV = global_index("ARGV");
    set_global(v_NR, number(0));
    set_global(v_NF, number(0));
    set_global(v_FNR, number(0));
    set_global_string(v_FS, " ");
    set_global_string(v_OFS, " ");
    set_global_string(v_ORS, "\n");
    set_global_string(v_RS, "\n");
    set_global_string(v_SUBSEP, "\034");
    set_global(v_RSTART, number(0));
    set_global(v_RLENGTH, number(-1));
    set_global_string(v_CONVFMT, "%.6g");
    set_global_string(v_OFMT, "%.6g");
    Array *env = array_of(globals[v_ENVIRON]);
    for (char **e = environ; e && *e; e++) {
        const char *equals = strchr(*e, '=');
        if (!equals)
            continue;
        Str *key = str_new(*e, (size_t)(equals - *e));
        Value *place = array_get(env, key);
        str_unref(key);
        *place = strnum(str_of(equals + 1));
    }
    ensure_fields(0);
    fields[0] = string(str_new("", 0));

    Buffer program = {0};
    int have_program = 0, option;
    char **assignments = NULL;
    int assignment_count = 0;
    while ((option = getopt(argc, argv, "F:v:f:")) != -1) {
        switch (option) {
        case 'F': {
            /* -Ft is a tab, as POSIX says. */
            Str *fs = strcmp(optarg, "t") == 0 ? str_of("\t") : unescape(optarg);
            set_global(v_FS, string(fs));
            break;
        }
        case 'v':
            if (!is_assignment(optarg)) {
                fprintf(stderr, "%s: `%s' argument to `-v' not in `var=value' form\n", program_name, optarg);
                return 1;
            }
            assignments = grow(assignments, (size_t)(assignment_count + 1) * sizeof *assignments);
            assignments[assignment_count++] = optarg;
            break;
        case 'f': {
            FILE *f = strcmp(optarg, "-") == 0 ? stdin : fopen(optarg, "r");
            if (!f) {
                fprintf(stderr, "%s: can't open source file `%s' for reading: %s\n", program_name, optarg, strerror(errno));
                return 2;
            }
            char chunk[4096];
            size_t got;
            while ((got = fread(chunk, 1, sizeof chunk, f)) > 0)
                buffer_add(&program, chunk, got);
            buffer_char(&program, '\n');
            if (f != stdin)
                fclose(f);
            have_program = 1;
            break;
        }
        default:
            fprintf(stderr, "usage: awk [-F FS] [-v NAME=VALUE]... 'PROGRAM' | -f FILE... [ARGUMENT...]\n");
            return 1;
        }
    }
    for (int i = 0; i < assignment_count; i++)
        assignment_operand(assignments[i]);
    free(assignments);
    if (!have_program) {
        if (optind >= argc) {
            fprintf(stderr, "usage: awk [-F FS] [-v NAME=VALUE]... 'PROGRAM' | -f FILE... [ARGUMENT...]\n");
            return 1;
        }
        buffer_add(&program, argv[optind], strlen(argv[optind]));
        optind++;
    }
    if (!program.s)
        buffer_add(&program, "", 0);
    source = program.s;
    source_length = program.length;
    lex();
    parse();

    /* ARGV and ARGC. */
    Array *args = array_of(globals[v_ARGV]);
    {
        Str *key = str_of("0");
        *array_get(args, key) = string(str_of("awk"));
        str_unref(key);
    }
    int count = 1;
    for (int i = optind; i < argc; i++, count++) {
        char text[32];
        snprintf(text, sizeof text, "%d", count);
        Str *key = str_of(text);
        *array_get(args, key) = strnum(str_of(argv[i]));
        str_unref(key);
    }
    set_global(v_ARGC, number(count));

    if (setjmp(exiting)) {
        frame = NULL;
        depth = 0;
        goto end;
    }
    in_begin = 1;
    for (int i = 0; i < begin_count; i++)
        exec(begins[i]);
    in_begin = 0;
    if (rule_count == 0 && end_count == 0)
        finish();
    if (setjmp(next_record)) {
        frame = NULL;
        depth = 0;
    }
    for (;;) {
        Str *record = next_main_record();
        if (!record)
            break;
        set_record(record);
        run_rules();
    }
end:
    in_end = 1;
    if (setjmp(exiting))
        finish();
    for (int i = 0; i < end_count; i++)
        exec(ends[i]);
    finish();
    return 0;
}
