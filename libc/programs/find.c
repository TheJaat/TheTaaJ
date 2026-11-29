/* find - files by their names, kinds, sizes and times.
 *
 *   find [PATH...] [EXPRESSION]
 *
 * Walks each PATH (. if none) and everything under it, and evaluates
 * the expression for each name it meets, printing those for which it
 * is true if the expression prints nothing itself. As POSIX has it:
 *   -name PATTERN   the last name matches the pattern (fnmatch)
 *   -path PATTERN   the whole path does
 *   -type f | d     a file, a directory
 *   -newer FILE     changed after FILE
 *   -size N[c]      N blocks of 512 bytes (rounded up), or N bytes with
 *                   c; +N more, -N fewer
 *   -empty          an empty file, or a directory with nothing in it
 *   -print          print it (true)
 *   -prune          go no further down (true)
 *   -exec CMD ;     run CMD, each {} the path: true if it exits with 0
 *   ! E,  E -a E (or E E),  E -o E,  ( E )
 * and GNU's -maxdepth N and -mindepth N, which scripts use: how deep to
 * go, and from how deep to evaluate (PATH itself is 0).
 *
 * Standard C and POSIX only: the tools check holds it to GNU's find
 * (TheTaaJ J47). On TheTaaJ, which has no fork, -exec starts the
 * command with posix_spawn. */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <dirent.h>
#include <errno.h>
#include <fnmatch.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>

extern char **environ;

enum kind { AND, OR, NOT, NAME, PATH, TYPE, NEWER, SIZE, EMPTY, PRINT, PRUNE, EXEC, TRUE };

struct node {
    enum kind kind;
    struct node *left, *right;
    const char *text;     /* NAME, PATH: the pattern */
    char type;            /* TYPE: 'f' or 'd' */
    struct timespec when; /* NEWER */
    long long size;       /* SIZE */
    int compare, bytes;   /* SIZE: -1, 0, +1; in bytes, not blocks */
    char **command;       /* EXEC: the words, up to the ; */
};

static char **words;
static int word_count, at;
static int max_depth = -1, min_depth = 0, prints, status;

static void usage(const char *why)
{
    fprintf(stderr, "find: %s\n", why);
    exit(1);
}

static struct node *node(enum kind kind)
{
    struct node *n = calloc(1, sizeof *n);
    if (!n)
        usage("out of memory");
    n->kind = kind;
    return n;
}

static const char *argument(const char *option)
{
    if (at >= word_count) {
        fprintf(stderr, "find: %s needs an argument\n", option);
        exit(1);
    }
    return words[at++];
}

static struct node *or_expression(void);

/* A primary, a !, or a parenthesised expression. */
static struct node *primary(void)
{
    if (at >= word_count)
        usage("an expression ends where one more is needed");
    const char *word = words[at++];
    struct node *n;
    if (strcmp(word, "!") == 0) {
        n = node(NOT);
        n->left = primary();
    } else if (strcmp(word, "(") == 0) {
        n = or_expression();
        if (at >= word_count || strcmp(words[at++], ")") != 0)
            usage("a ( with no ) after it");
    } else if (strcmp(word, "-name") == 0 || strcmp(word, "-path") == 0) {
        n = node(word[1] == 'n' ? NAME : PATH);
        n->text = argument(word);
    } else if (strcmp(word, "-type") == 0) {
        n = node(TYPE);
        const char *type = argument(word);
        if (strcmp(type, "f") != 0 && strcmp(type, "d") != 0)
            usage("-type: only f (a file) and d (a directory) are here");
        n->type = type[0];
    } else if (strcmp(word, "-newer") == 0) {
        n = node(NEWER);
        const char *file = argument(word);
        struct stat st;
        if (stat(file, &st) != 0) {
            fprintf(stderr, "find: %s: %s\n", file, strerror(errno));
            exit(1);
        }
        n->when = st.st_mtim;
    } else if (strcmp(word, "-size") == 0) {
        n = node(SIZE);
        const char *size = argument(word);
        n->compare = *size == '+' ? 1 : *size == '-' ? -1 : 0;
        char *end;
        n->size = strtoll(size + (n->compare != 0), &end, 10);
        n->bytes = *end == 'c';
        if (end == size + (n->compare != 0) || (*end && strcmp(end, "c") != 0))
            usage("-size: a number of blocks, or of bytes with c");
    } else if (strcmp(word, "-empty") == 0) {
        n = node(EMPTY);
    } else if (strcmp(word, "-print") == 0) {
        n = node(PRINT);
        prints = 1;
    } else if (strcmp(word, "-prune") == 0) {
        n = node(PRUNE);
    } else if (strcmp(word, "-exec") == 0) {
        n = node(EXEC);
        prints = 1;
        int start = at;
        while (at < word_count && strcmp(words[at], ";") != 0)
            at++;
        if (at >= word_count || at == start)
            usage("-exec: a command, then ;");
        n->command = calloc((size_t)(at - start) + 1, sizeof *n->command);
        if (!n->command)
            usage("out of memory");
        memcpy(n->command, words + start, (size_t)(at - start) * sizeof *n->command);
        at++;
    } else if (strcmp(word, "-maxdepth") == 0 || strcmp(word, "-mindepth") == 0) {
        const char *depth = argument(word);
        char *end;
        long n_depth = strtol(depth, &end, 10);
        if (*end || n_depth < 0)
            usage("a depth is a number from 0 up");
        if (word[2] == 'a')
            max_depth = (int)n_depth;
        else
            min_depth = (int)n_depth;
        n = node(TRUE);
    } else {
        fprintf(stderr, "find: %s: not an expression this find knows\n", word);
        exit(1);
    }
    return n;
}

/* Primaries side by side, or with -a between them: all true. */
static struct node *and_expression(void)
{
    struct node *left = primary();
    while (at < word_count && strcmp(words[at], "-o") != 0 && strcmp(words[at], ")") != 0) {
        if (strcmp(words[at], "-a") == 0)
            at++;
        struct node *both = node(AND);
        both->left = left;
        both->right = primary();
        left = both;
    }
    return left;
}

static struct node *or_expression(void)
{
    struct node *left = and_expression();
    while (at < word_count && strcmp(words[at], "-o") == 0) {
        at++;
        struct node *either = node(OR);
        either->left = left;
        either->right = and_expression();
        left = either;
    }
    return left;
}

/* -exec: the command run, each {} the path; true if it exited with 0. */
static int run(char **command, const char *path)
{
    int count = 0;
    while (command[count])
        count++;
    char **argv = calloc((size_t)count + 1, sizeof *argv);
    if (!argv)
        usage("out of memory");
    for (int i = 0; i < count; i++)
        argv[i] = strcmp(command[i], "{}") == 0 ? (char *)path : command[i];
    pid_t child;
    int ok = 0;
    if (posix_spawnp(&child, argv[0], NULL, NULL, argv, environ) == 0) {
        int how;
        ok = waitpid(child, &how, 0) == child && WIFEXITED(how) && WEXITSTATUS(how) == 0;
    } else {
        fprintf(stderr, "find: %s: %s\n", argv[0], strerror(errno));
        status = 1;
    }
    free(argv);
    return ok;
}

static int is_empty(const char *path, const struct stat *st)
{
    if (S_ISREG(st->st_mode))
        return st->st_size == 0;
    if (!S_ISDIR(st->st_mode))
        return 0;
    DIR *dir = opendir(path);
    if (!dir)
        return 0;
    struct dirent *entry;
    int empty = 1;
    while (empty && (entry = readdir(dir)))
        empty = strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0;
    closedir(dir);
    return empty;
}

/* The expression, for `path`; `*prune` set by -prune. */
static int evaluate(const struct node *n, const char *path, const struct stat *st, int *prune)
{
    switch (n->kind) {
    case AND: return evaluate(n->left, path, st, prune) && evaluate(n->right, path, st, prune);
    case OR: return evaluate(n->left, path, st, prune) || evaluate(n->right, path, st, prune);
    case NOT: return !evaluate(n->left, path, st, prune);
    case NAME: {
        /* The last name: "a/b/" is b; "/" is itself. */
        size_t length = strlen(path);
        while (length > 1 && path[length - 1] == '/')
            length--;
        char last[4096];
        size_t start = length;
        while (start > 0 && path[start - 1] != '/')
            start--;
        if (start == length && length > 0)
            start = 0;
        snprintf(last, sizeof last, "%.*s", (int)(length - start), path + start);
        return fnmatch(n->text, last, 0) == 0;
    }
    case PATH: return fnmatch(n->text, path, 0) == 0;
    case TYPE: return n->type == 'd' ? S_ISDIR(st->st_mode) : S_ISREG(st->st_mode);
    case NEWER:
        return st->st_mtim.tv_sec > n->when.tv_sec || (st->st_mtim.tv_sec == n->when.tv_sec && st->st_mtim.tv_nsec > n->when.tv_nsec);
    case SIZE: {
        long long size = n->bytes ? (long long)st->st_size : ((long long)st->st_size + 511) / 512;
        return n->compare > 0 ? size > n->size : n->compare < 0 ? size < n->size : size == n->size;
    }
    case EMPTY: return is_empty(path, st);
    case PRINT: puts(path); return 1;
    case PRUNE: *prune = 1; return 1;
    case EXEC: return run(n->command, path);
    case TRUE: return 1;
    }
    return 0;
}

static void walk(const char *path, int depth, const struct node *expression)
{
    struct stat st;
    if (lstat(path, &st) != 0) {
        fprintf(stderr, "find: %s: %s\n", path, strerror(errno));
        status = 1;
        return;
    }
    int prune = 0;
    if (depth >= min_depth) {
        int true_here = expression ? evaluate(expression, path, &st, &prune) : 1;
        if (true_here && !prints)
            puts(path);
    }
    if (!S_ISDIR(st.st_mode) || prune || (max_depth >= 0 && depth >= max_depth))
        return;
    DIR *dir = opendir(path);
    if (!dir) {
        fprintf(stderr, "find: %s: %s\n", path, strerror(errno));
        status = 1;
        return;
    }
    struct dirent *entry;
    while ((entry = readdir(dir))) {
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0)
            continue;
        size_t length = strlen(path);
        char *child = malloc(length + strlen(entry->d_name) + 2);
        if (!child)
            usage("out of memory");
        sprintf(child, "%s%s%s", path, length && path[length - 1] == '/' ? "" : "/", entry->d_name);
        walk(child, depth + 1, expression);
        free(child);
    }
    closedir(dir);
}

int main(int argc, char **argv)
{
    int paths = 1;
    while (paths < argc && argv[paths][0] != '-' && strcmp(argv[paths], "!") != 0 && strcmp(argv[paths], "(") != 0)
        paths++;
    words = argv + paths;
    word_count = argc - paths;
    struct node *expression = word_count ? or_expression() : NULL;
    if (at < word_count) {
        fprintf(stderr, "find: %s: not where it is\n", words[at]);
        return 1;
    }
    if (paths == 1)
        walk(".", 0, expression);
    for (int i = 1; i < paths; i++)
        walk(argv[i], 0, expression);
    return status;
}
