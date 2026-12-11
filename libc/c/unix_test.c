/* unix_test.c - unix.c's basename, dirname, fnmatch, getopt and the
 * environment, against this machine's.
 *
 * Runs on the host, not in TheTaaJ. unix.c is compiled for the host as
 * it is, and the names it defines changed in the object file (objcopy:
 * taaj_fnmatch for fnmatch), so that it sits in one program with the
 * host's own. glob is not asked here: it reads directories through
 * TheTaaJ's dirent and stat, which are not the host's (clib.c checks it
 * on TheTaaJ).
 *
 *   basename, dirname   awkward paths: slashes doubled, at the ends,
 *                       alone; the same answer as the host's
 *   fnmatch             patterns and names chosen to be awkward, with
 *                       each set of flags: the same answer
 *   getopt              option lists, grouped, with arguments joined
 *                       and apart, unknown, missing, after "--", and
 *                       started again with optind = 0
 *   getopt_long        long options: whole, a prefix, ambiguous, with
 *                       "=value" and apart, optional, a flag, unknown,
 *                       missing; getopt_long_only's "-name"; against the
 *                       host's (glibc's, POSIXLY_CORRECT: no reordering)
 *   getloadavg          the host's /proc/loadavg read: what the host's
 *                       says, give or take what changed in between
 *   setenv and the rest set, replaced, kept, removed, and listed
 *
 * Built and run by `make libc-test`. */

#define _GNU_SOURCE
#include <fnmatch.h>
#include <getopt.h>
#include <libgen.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int taaj_errno;

/* errno.h's errno is (*__errno_location()): this one here. */
int *taaj___errno_location(void)
{
    return &taaj_errno;
}

char *taaj_basename(char *path);
char *taaj_dirname(char *path);
int taaj_fnmatch(const char *pattern, const char *string, int flags);
int taaj_getopt(int argc, char *const argv[], const char *optstring);
int taaj_getopt_long(int argc, char *const argv[], const char *optstring, const struct option *longopts, int *longindex);
int taaj_getloadavg(double loads[], int n);
int taaj_getopt_long_only(int argc, char *const argv[], const char *optstring, const struct option *longopts, int *longindex);
extern char *taaj_optarg;
extern int taaj_optind, taaj_opterr, taaj_optopt;
char *taaj_getenv(const char *name);
int taaj_setenv(const char *name, const char *value, int overwrite);
int taaj_unsetenv(const char *name);
int taaj_putenv(char *entry);
extern char **taaj_environ;

/* popen's other half is spawn.rs, which is not here: popen is not asked
 * (pipes.c checks it on TheTaaJ), only linked. */
int __taaj_popen(const char *command, int writing)
{
    (void)command;
    (void)writing;
    return -1;
}

int __taaj_pclose(int fd)
{
    (void)fd;
    return -1;
}

/* TheTaaJ's fnmatch.h values: the host's may differ. */
#define T_NOESCAPE 0x01
#define T_PATHNAME 0x02
#define T_PERIOD 0x04

static int checks, failures;

static void check(int held, const char *what)
{
    checks++;
    if (!held) {
        failures++;
        fprintf(stderr, "unix: failed: %s\n", what);
    }
}

static void paths(void)
{
    const char *cases[] = {"", "/", "//", "a", "a/", "a//", "/a", "/a/", "a/b", "a/b/", "a//b", "/a/b",
                           "/a/b/", "./a", "../a/b", "a/./b", ".", "..", "/.", "a/b/c/d", "///a///b///"};
    for (size_t n = 0; n < sizeof cases / sizeof *cases; n++) {
        char mine[64], theirs[64], what[128];
        strcpy(mine, cases[n]);
        strcpy(theirs, cases[n]);
        snprintf(what, sizeof what, "basename(\"%s\")", cases[n]);
        check(strcmp(taaj_basename(mine), __xpg_basename(theirs)) == 0, what);
        strcpy(mine, cases[n]);
        strcpy(theirs, cases[n]);
        snprintf(what, sizeof what, "dirname(\"%s\")", cases[n]);
        /* "//" may be "/" or "//", as POSIX allows: glibc says "//". */
        const char *got = taaj_dirname(mine);
        check(strcmp(got, dirname(theirs)) == 0 || (strcmp(cases[n], "//") == 0 && strcmp(got, "/") == 0), what);
    }
    check(strcmp(taaj_basename(NULL), ".") == 0 && strcmp(taaj_dirname(NULL), ".") == 0, "NULL is \".\"");
}

static void patterns(void)
{
    const char *list[][2] = {
        {"*", "anything"}, {"*", ""}, {"*", ".hidden"}, {".*", ".hidden"}, {"*.c", "main.c"}, {"*.c", "main.h"},
        {"*.c", ".c"}, {"?", "a"}, {"?", ""}, {"?", "ab"}, {"?", "."}, {"a?c", "abc"}, {"a*b*c", "aXbYc"},
        {"a*b*c", "aXbY"}, {"*a*", "banana"}, {"**", "x"}, {"[abc]", "b"}, {"[abc]", "d"}, {"[a-c]x", "bx"},
        {"[!a-c]", "d"}, {"[!a-c]", "b"}, {"[^a]", "b"}, {"[]]", "]"}, {"[]a]", "a"}, {"[!]]", "x"},
        {"[a-]", "-"}, {"[", "["}, {"[ab", "[ab"}, {"a[", "a["}, {"\\*", "*"}, {"\\*", "x"}, {"a\\", "a\\"},
        {"\\[a]", "[a]"}, {"[\\]]", "]"}, {"*/*", "a/b"}, {"*", "a/b"}, {"a/*", "a/.b"}, {"a?b", "a/b"},
        {"a[/]b", "a/b"}, {"src/*.c", "src/x.c"}, {"*.[ch]", "x.h"}, {"*.[ch]", "x.o"}, {"x*y*z", "xyz"},
        {"*x", "xxxx"}, {"*?*", "ab"}, {"a*", "a"},
    };
    int flags[] = {0, T_PATHNAME, T_PERIOD, T_PATHNAME | T_PERIOD, T_NOESCAPE};
    int host[] = {0, FNM_PATHNAME, FNM_PERIOD, FNM_PATHNAME | FNM_PERIOD, FNM_NOESCAPE};
    for (size_t n = 0; n < sizeof list / sizeof *list; n++) {
        for (size_t f = 0; f < sizeof flags / sizeof *flags; f++) {
            char what[128];
            snprintf(what, sizeof what, "fnmatch(\"%s\", \"%s\", flags %d)", list[n][0], list[n][1], flags[f]);
            int mine = taaj_fnmatch(list[n][0], list[n][1], flags[f]);
            int theirs = fnmatch(list[n][0], list[n][1], host[f]);
            check((mine == 0) == (theirs == 0), what);
        }
    }
}

/* Runs taaj_getopt over words, writing what it says: "a", "b=x", "?c",
 * ":c", then "|" and the words left. */
static void options(const char *optstring, char **words, char *out)
{
    int argc = 0;
    while (words[argc] != NULL)
        argc++;
    *out = '\0';
    int c;
    taaj_opterr = 0;
    while ((c = taaj_getopt(argc, words, optstring)) != -1) {
        char one[32];
        if (c == '?' || c == ':')
            snprintf(one, sizeof one, "%c%c ", c, taaj_optopt);
        else if (strchr(optstring, c) && strchr(optstring, c)[1] == ':')
            snprintf(one, sizeof one, "%c=%s ", c, taaj_optarg);
        else
            snprintf(one, sizeof one, "%c ", c);
        strcat(out, one);
    }
    strcat(out, "|");
    for (int n = taaj_optind; n < argc; n++) {
        strcat(out, " ");
        strcat(out, words[n]);
    }
}

static void getopts(void)
{
    struct {
        const char *optstring;
        char *words[8];
        const char *expected;
    } cases[] = {
        {"ab", {"p", "-a", "-b", "x", NULL}, "a b | x"},
        {"ab", {"p", "-ab", "x", NULL}, "a b | x"},
        {"o:", {"p", "-o", "out", "in", NULL}, "o=out | in"},
        {"o:", {"p", "-oout", "in", NULL}, "o=out | in"},
        {"ao:", {"p", "-aofile", NULL}, "a o=file |"},
        {"a", {"p", "-x", "-a", NULL}, "?x a |"},
        {"o:", {"p", "-o", NULL}, "?o |"},
        {":o:", {"p", "-o", NULL}, ":o |"},
        {"a", {"p", "-a", "--", "-a", NULL}, "a | -a"},
        {"a", {"p", "x", "-a", NULL}, "| x -a"},
        {"a", {"p", "-", "-a", NULL}, "| - -a"},
        {"+ehij:k", {"p", "-e", "-j4", "-k", "all", NULL}, "e j=4 k | all"},
        {"a", {"p", NULL}, "|"},
    };
    for (size_t n = 0; n < sizeof cases / sizeof *cases; n++) {
        char out[256];
        taaj_optind = 0;
        options(cases[n].optstring, cases[n].words, out);
        char what[300];
        snprintf(what, sizeof what, "getopt case %zu: \"%s\", expected \"%s\"", n, out, cases[n].expected);
        check(strcmp(out, cases[n].expected) == 0, what);
    }
    /* Started again partway: optind = 0, as make does between MAKEFLAGS
     * and the command line. */
    char *first[] = {"p", "-ab", "rest", NULL};
    char *second[] = {"p", "-a", NULL};
    char out[256];
    taaj_optind = 0;
    taaj_getopt(3, first, "ab");
    taaj_optind = 0;
    options("ab", second, out);
    check(strcmp(out, "a |") == 0, "optind = 0 starts again, even in the middle of \"-ab\"");
}

/* Runs a getopt_long (mine or the host's) over words, writing what it
 * says: "v", "C=dir", "L3" (a long option's index), "F" (a flag set),
 * "?", ":", then "|" and the words left. */
typedef int long_function(int, char *const[], const char *, const struct option *, int *);
static int flag;
static const struct option longs[] = {
    {"version", no_argument, NULL, 'V'},
    {"verbose", no_argument, NULL, 'v'},
    {"directory", required_argument, NULL, 'C'},
    {"color", optional_argument, NULL, 'c'},
    {"quiet", no_argument, &flag, 7},
    {"help", no_argument, NULL, 'h'},
    {NULL, 0, NULL, 0},
};

static void long_options(long_function *get, int *ind, char **opt_arg, const char *optstring, char **words, char *out)
{
    int argc = 0;
    while (words[argc] != NULL)
        argc++;
    *out = '\0';
    int c, index;
    flag = 0;
    while ((index = -1, c = get(argc, words, optstring, longs, &index)) != -1) {
        char one[64];
        if (c == '?' || c == ':')
            snprintf(one, sizeof one, "%c ", c);
        else if (c == 0)
            snprintf(one, sizeof one, "F%d ", flag);
        else if (*opt_arg != NULL && (strchr("Cco", c) != NULL))
            snprintf(one, sizeof one, "%c=%s ", c, *opt_arg);
        else
            snprintf(one, sizeof one, "%c ", c);
        strcat(out, one);
        if (index >= 0) {
            snprintf(one, sizeof one, "L%d ", index);
            strcat(out, one);
        }
    }
    strcat(out, "|");
    for (int n = *ind; n < argc; n++) {
        strcat(out, " ");
        strcat(out, words[n]);
    }
}

static void long_getopts(void)
{
    struct {
        int only;
        const char *optstring;
        char *words[8];
    } cases[] = {
        {0, "vC:", {"p", "--version", "-v", "x", NULL}},
        {0, "vC:", {"p", "--verb", "--vers", NULL}},
        {0, "vC:", {"p", "--ver", "x", NULL}},
        {0, "vC:", {"p", "--directory=out", "--directory", "in", "rest", NULL}},
        {0, "vC:", {"p", "--dir", NULL}},
        {0, ":vC:", {"p", "--dir", NULL}},
        {0, "vC:", {"p", "--color", "--color=always", "x", NULL}},
        {0, "vC:", {"p", "--quiet", "-C", "d", NULL}},
        {0, "vC:", {"p", "--nothing", "-v", NULL}},
        {0, "vC:", {"p", "--help=yes", NULL}},
        {0, "vC:", {"p", "-v", "--", "--help", NULL}},
        {0, "vC:", {"p", "-vCdir", "--help", NULL}},
        {0, "vC:", {"p", "x", "--help", NULL}},
        {1, "vC:", {"p", "-help", "-v", "-dir", "d", NULL}},
        {1, "vC:", {"p", "-vC", "d", "--quiet", NULL}},
        {1, "vhC:", {"p", "-h", "-he", "-x", NULL}},
        {1, "vC:", {"p", "-h", "-q", NULL}},
    };
    for (size_t n = 0; n < sizeof cases / sizeof *cases; n++) {
        char mine[256], theirs[256];
        taaj_optind = 0;
        taaj_opterr = 0;
        long_options(cases[n].only ? taaj_getopt_long_only : taaj_getopt_long, &taaj_optind, &taaj_optarg, cases[n].optstring, cases[n].words, mine);
        /* The host's, told not to reorder ("+"), and started again. */
        char host_optstring[16];
        snprintf(host_optstring, sizeof host_optstring, "+%s", cases[n].optstring);
        if (cases[n].optstring[0] == ':')
            snprintf(host_optstring, sizeof host_optstring, ":+%s", cases[n].optstring + 1);
        optind = 0;
        opterr = 0;
        long_options(cases[n].only ? getopt_long_only : getopt_long, &optind, &optarg, host_optstring, cases[n].words, theirs);
        char what[600];
        snprintf(what, sizeof what, "getopt_long case %zu: \"%s\", the host's \"%s\"", n, mine, theirs);
        check(strcmp(mine, theirs) == 0, what);
    }
}

static int listed(const char *entry)
{
    for (char **e = taaj_environ; *e != NULL; e++)
        if (strcmp(*e, entry) == 0)
            return 1;
    return 0;
}

static void environment(void)
{
    check(taaj_environ != NULL && taaj_environ[0] == NULL, "it starts empty");
    check(taaj_getenv("HOME") == NULL, "nothing is set");
    check(taaj_setenv("CC", "clang", 1) == 0 && strcmp(taaj_getenv("CC"), "clang") == 0, "setenv, getenv");
    check(taaj_setenv("CC", "tcc", 0) == 0 && strcmp(taaj_getenv("CC"), "clang") == 0, "overwrite 0 keeps it");
    check(taaj_setenv("CC", "tcc", 1) == 0 && strcmp(taaj_getenv("CC"), "tcc") == 0, "overwrite 1 replaces it");
    check(taaj_setenv("C", "short", 1) == 0 && strcmp(taaj_getenv("C"), "short") == 0 && strcmp(taaj_getenv("CC"), "tcc") == 0,
          "a name that is the start of another is not it");
    check(taaj_setenv("EMPTY", "", 1) == 0 && taaj_getenv("EMPTY") != NULL && *taaj_getenv("EMPTY") == '\0', "an empty value is set");
    for (int n = 0; n < 50; n++) {
        char name[16];
        snprintf(name, sizeof name, "V%d", n);
        taaj_setenv(name, name, 1);
    }
    check(strcmp(taaj_getenv("V49"), "V49") == 0 && strcmp(taaj_getenv("V0"), "V0") == 0, "fifty more");
    check(listed("CC=tcc") && listed("V7=V7") && !listed("CC=clang"), "environ lists them");
    static char entry[] = "MINE=one";
    check(taaj_putenv(entry) == 0 && strcmp(taaj_getenv("MINE"), "one") == 0, "putenv");
    entry[5] = 'X';
    check(strcmp(taaj_getenv("MINE"), "Xne") == 0, "putenv keeps the string itself");
    check(taaj_unsetenv("CC") == 0 && taaj_getenv("CC") == NULL && strcmp(taaj_getenv("C"), "short") == 0, "unsetenv");
    check(taaj_unsetenv("CC") == 0, "unsetenv of nothing");
    check(taaj_setenv("A=B", "x", 1) == -1 && taaj_setenv("", "x", 1) == -1 && taaj_unsetenv("") == -1, "bad names refused");
    check(taaj_putenv((char *)"NOEQUALS") == -1, "putenv without '='");
    int count = 0;
    for (char **e = taaj_environ; *e != NULL; e++)
        count++;
    check(count == 53, "and the list is the right length");
}

int main(void)
{
    paths();
    patterns();
    getopts();
    long_getopts();
    {
        double mine[3] = {-1, -1, -1}, theirs[3];
        check(taaj_getloadavg(mine, 3) == 3 && getloadavg(theirs, 3) == 3, "getloadavg reads three");
        for (int i = 0; i < 3; i++)
            check(mine[i] >= 0 && mine[i] - theirs[i] < 2 && theirs[i] - mine[i] < 2, "getloadavg says what the host's does");
        double one[3] = {-1, -1, -1};
        check(taaj_getloadavg(one, 1) == 1 && one[1] == -1, "getloadavg(loads, 1) fills one");
        check(taaj_getloadavg(one, 0) == 0, "getloadavg(loads, 0) is 0");
    }
    environment();
    if (failures) {
        printf("unix: %d of %d checks failed\n", failures, checks);
        return 1;
    }
    printf("unix: %d checks, all the same as the host's or as POSIX says\n", checks);
    return 0;
}
