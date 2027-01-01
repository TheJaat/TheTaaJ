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
 *   scandir             a directory made on the host: the same names, in
 *                       the same order, as the host's, kept and not
 *   sendmsg, recvmsg    a datagram to this machine over the host's own
 *                       UDP: gathered from two buffers, spread over two;
 *                       control data refused (socketpair is sockets.rs's
 *                       since k264-4: clib.c checks it on TheTaaJ). The
 *                       control data's parts unix.c makes itself
 *                       (webkit-1): the descriptors an SCM_RIGHTS gives
 *                       sockets.rs, what is not well formed, and the
 *                       SCM_RIGHTS message recvmsg writes - with
 *                       sockets.rs's __taaj_sendmsg and __taaj_recvmsg
 *                       played below
 *   setenv and the rest set, replaced, kept, removed, and listed
 *
 * Built and run by `make libc-test`. */

#define _GNU_SOURCE
#include <fnmatch.h>
#include <getopt.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <errno.h>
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
ssize_t taaj_sendmsg(int socket, const struct msghdr *message, int flags);
ssize_t taaj_recvmsg(int socket, struct msghdr *message, int flags);

/* sockets.rs's halves of sendmsg and recvmsg, played here (webkit-1):
 * no host socket is one of TheTaaJ's SOCK_SEQPACKET pairs, so control
 * data is EOPNOTSUPP and receiving is recvfrom's - as sockets.rs does.
 * What unix.c handed over is kept to be looked at, and a receive can be
 * told to say descriptors and flags. */
static struct {
    int fds[8];
    size_t fd_count;
    int bad;
    int calls;
} handed;
static int receive_fds[8];
static size_t receive_count;
static int receive_said;

ssize_t __taaj_sendmsg(int socket, const void *buffer, size_t count, int flags, const void *address, socklen_t length,
                       const int *fds, size_t fd_count, int bad)
{
    (void)socket, (void)buffer, (void)count, (void)flags, (void)address, (void)length;
    handed.calls++;
    handed.fd_count = fd_count;
    handed.bad = bad;
    memset(handed.fds, -1, sizeof handed.fds);
    memcpy(handed.fds, fds, (fd_count < 8 ? fd_count : 8) * sizeof(int));
    taaj_errno = EOPNOTSUPP;
    return -1;
}

ssize_t __taaj_recvmsg(int socket, void *buffer, size_t count, int flags, void *address, socklen_t *length,
                       int *fds, size_t room, size_t *received, int *said)
{
    ssize_t got = recvfrom(socket, buffer, count, flags & MSG_DONTWAIT, address, length);
    if (got < 0)
        taaj_errno = errno;
    size_t given = receive_count < room ? receive_count : room;
    memcpy(fds, receive_fds, given * sizeof(int));
    *received = got < 0 ? 0 : given;
    *said = got < 0 ? 0 : receive_said;
    return got;
}
#include <dirent.h>
int taaj_scandir(const char *path, struct dirent ***list, int (*keep)(const struct dirent *),
                 int (*order)(const struct dirent **, const struct dirent **));
int taaj_alphasort(const struct dirent **a, const struct dirent **b);

static int not_hidden(const struct dirent *entry)
{
    return entry->d_name[0] != '.';
}
int taaj_getopt_long_only(int argc, char *const argv[], const char *optstring, const struct option *longopts, int *longindex);
extern char *taaj_optarg;
extern int taaj_optind, taaj_opterr, taaj_optopt;
char *taaj_getenv(const char *name);
int taaj_setenv(const char *name, const char *value, int overwrite);
int taaj_unsetenv(const char *name);
int taaj_putenv(char *entry);
/* unix.c's access (its mkfifo's): the host's, with the host's errno put
 * in unix.c's (the Makefile renames the call). */
int unix_test_access(const char *path, int mode)
{
    int answer = access(path, mode);
    taaj_errno = errno;
    return answer;
}
int taaj_posix_openpt(int flags);
int taaj_grantpt(int fd);
int taaj_unlockpt(int fd);
int taaj_mkfifo(const char *path, mode_t mode);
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
        /* Character classes (libc-conf-1). */
        {"[[:alpha:]]", "a"}, {"[[:alpha:]]", "1"}, {"[[:digit:]x]", "x"}, {"[![:digit:]]", "7"},
        {"*[[:alpha:]]/*[[:alnum:]]", "a/b"}, {"[[:upper:][:punct:]]", "!"}, {"[[:space:]]", " "},
        {"[[:xdigit:]]", "G"}, {"[[:nope:]]", "n"}, {"[[:alpha:]", "a"}, {"[[:alpha]", "a"},
        {"[a[:digit:]]", "5"}, {"[[:nope:]]", "[[:nope:]]"}, {"[[:]a[:alpha:]", "a"}, {"[[:Alpha:]]", "a"}, {"[[:blank:]]", "\t"}, {"[[:lower:]]", "A"},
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
        char directory[] = "/tmp/taaj-scandir-XXXXXX";
        check(mkdtemp(directory) != NULL, "a directory for scandir");
        const char *names[] = {"zeta", "alpha", "Beta", ".hidden", "mid"};
        for (size_t i = 0; i < sizeof names / sizeof *names; i++) {
            char path[128];
            snprintf(path, sizeof path, "%s/%s", directory, names[i]);
            FILE *file = fopen(path, "w");
            if (file)
                fclose(file);
        }
        for (int kept = 0; kept < 2; kept++) {
            struct dirent **mine = NULL, **theirs = NULL;
            int n = taaj_scandir(directory, &mine, kept ? not_hidden : NULL, taaj_alphasort);
            int m = scandir(directory, &theirs, kept ? not_hidden : NULL, alphasort);
            int same = n == m && n == (kept ? 4 : 7);
            for (int i = 0; same && i < n; i++)
                same = strcmp(mine[i]->d_name, theirs[i]->d_name) == 0;
            check(same, kept ? "scandir with a filter: the host's names, in its order" : "scandir: the host's names, in its order");
            for (int i = 0; i < n; i++)
                free(mine[i]);
            for (int i = 0; i < m; i++)
                free(theirs[i]);
            free(mine);
            free(theirs);
        }
        struct dirent **none;
        taaj_errno = 0;
        check(taaj_scandir("/no/such/directory", &none, NULL, NULL) == -1, "scandir of no directory: -1");
        for (size_t i = 0; i < sizeof names / sizeof *names; i++) {
            char path[128];
            snprintf(path, sizeof path, "%s/%s", directory, names[i]);
            remove(path);
        }
        rmdir(directory);
    }
    {
        int udp = socket(AF_INET, SOCK_DGRAM, 0);
        struct sockaddr_in here = {0};
        here.sin_family = AF_INET;
        here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        socklen_t length = sizeof here;
        check(udp >= 0 && bind(udp, (struct sockaddr *)&here, sizeof here) == 0
                  && getsockname(udp, (struct sockaddr *)&here, &length) == 0, "a UDP socket on the host's loopback");
        char ab[] = "ab", cde[] = "cde";
        struct iovec out[2] = {{ab, 2}, {cde, 3}};
        struct msghdr sent = {0};
        sent.msg_name = &here;
        sent.msg_namelen = sizeof here;
        sent.msg_iov = out;
        sent.msg_iovlen = 2;
        check(taaj_sendmsg(udp, &sent, 0) == 5, "sendmsg gathers two buffers into one datagram");
        char first[3] = {0}, second[10] = {0};
        struct iovec in[2] = {{first, 3}, {second, 10}};
        struct sockaddr_in from = {0};
        char control[64];
        struct msghdr got = {0};
        got.msg_name = &from;
        got.msg_namelen = sizeof from;
        got.msg_iov = in;
        got.msg_iovlen = 2;
        got.msg_control = control;
        got.msg_controllen = sizeof control;
        check(taaj_recvmsg(udp, &got, 0) == 5 && memcmp(first, "abc", 3) == 0 && strcmp(second, "de") == 0,
              "recvmsg spreads it over two in turn");
        check(got.msg_controllen == 0 && got.msg_flags == 0, "recvmsg: no control data");
        check(got.msg_namelen == sizeof from && from.sin_port == here.sin_port, "recvmsg says who sent it");
        sent.msg_control = control;
        sent.msg_controllen = CMSG_SPACE(sizeof(int));
        taaj_errno = 0;
        check(taaj_sendmsg(udp, &sent, 0) == -1 && taaj_errno == EOPNOTSUPP, "sendmsg with control data: EOPNOTSUPP");
        /* The control data unix.c reads (webkit-1): an SCM_RIGHTS's
         * descriptors handed on in order, over two headers; more than 8
         * counted, 8 kept; what is not well formed said as `bad`; bytes
         * too few for a header after the last not looked at. */
        union {
            struct cmsghdr header;
            char bytes[CMSG_SPACE(10 * sizeof(int)) + CMSG_SPACE(sizeof(int)) + 8];
        } rights;
        memset(&rights, 0, sizeof rights);
        struct cmsghdr *one = &rights.header;
        one->cmsg_level = SOL_SOCKET;
        one->cmsg_type = SCM_RIGHTS;
        one->cmsg_len = CMSG_LEN(2 * sizeof(int));
        int two[2] = {7, 9};
        memcpy(CMSG_DATA(one), two, sizeof two);
        struct cmsghdr *next = (struct cmsghdr *)(rights.bytes + CMSG_SPACE(2 * sizeof(int)));
        next->cmsg_level = SOL_SOCKET;
        next->cmsg_type = SCM_RIGHTS;
        next->cmsg_len = CMSG_LEN(sizeof(int));
        int three = 11;
        memcpy(CMSG_DATA(next), &three, sizeof three);
        sent.msg_control = rights.bytes;
        sent.msg_controllen = CMSG_SPACE(2 * sizeof(int)) + CMSG_SPACE(sizeof(int)) + 4;
        handed.calls = 0;
        taaj_sendmsg(udp, &sent, 0);
        check(handed.calls == 1 && handed.bad == 0 && handed.fd_count == 3 && handed.fds[0] == 7 && handed.fds[1] == 9 && handed.fds[2] == 11,
              "sendmsg: two SCM_RIGHTS headers' descriptors handed on in order, 4 bytes after them passed over");
        memset(&rights, 0, sizeof rights);
        one->cmsg_level = SOL_SOCKET;
        one->cmsg_type = SCM_RIGHTS;
        one->cmsg_len = CMSG_LEN(10 * sizeof(int));
        for (int i = 0; i < 10; i++)
            memcpy(CMSG_DATA(one) + i * sizeof(int), &i, sizeof i);
        sent.msg_controllen = CMSG_SPACE(10 * sizeof(int));
        taaj_sendmsg(udp, &sent, 0);
        check(handed.bad == 0 && handed.fd_count == 10 && handed.fds[0] == 0 && handed.fds[7] == 7, "sendmsg: 10 descriptors counted, 8 handed on");
        one->cmsg_level = SOL_SOCKET + 1;
        taaj_sendmsg(udp, &sent, 0);
        check(handed.bad == EINVAL, "sendmsg: control data of another level: EINVAL, for sockets.rs to say on a pair");
        one->cmsg_level = SOL_SOCKET;
        one->cmsg_len = sent.msg_controllen + 1;
        taaj_sendmsg(udp, &sent, 0);
        check(handed.bad == EINVAL, "sendmsg: a header longer than the control data: EINVAL");
        one->cmsg_len = sizeof(struct cmsghdr) - 1;
        taaj_sendmsg(udp, &sent, 0);
        check(handed.bad == EINVAL, "sendmsg: a header shorter than itself: EINVAL");
        sent.msg_control = NULL;
        taaj_sendmsg(udp, &sent, 0);
        check(handed.bad == EFAULT, "sendmsg: a length of control data and none there: EFAULT");
        sent.msg_controllen = 0;
        sent.msg_iovlen = 1;
        check(taaj_sendmsg(udp, &sent, 0) == 2, "sendmsg of one buffer");
        got.msg_iovlen = 1;
        got.msg_iov[0].iov_len = 3;
        memset(first, 0, sizeof first);
        check(taaj_recvmsg(udp, &got, 0) == 2 && memcmp(first, "ab", 2) == 0, "recvmsg into one buffer");
        /* The SCM_RIGHTS message recvmsg writes (webkit-1): room as
         * Linux counts it, msg_controllen the bytes used, msg_flags as
         * said. */
        receive_fds[0] = 5, receive_fds[1] = 6, receive_fds[2] = 8;
        receive_count = 3;
        receive_said = 0x8; /* MSG_CTRUNC */
        sent.msg_iovlen = 1;
        check(taaj_sendmsg(udp, &sent, 0) == 2, "sendmsg of one buffer, again");
        memset(control, 0, sizeof control);
        got.msg_control = control;
        got.msg_controllen = CMSG_LEN(2 * sizeof(int));
        check(taaj_recvmsg(udp, &got, 0) == 2, "recvmsg with room for two descriptors");
        struct cmsghdr *header = CMSG_FIRSTHDR(&got);
        int fds_got[2] = {0, 0};
        if (header != NULL)
            memcpy(fds_got, CMSG_DATA(header), sizeof fds_got);
        check(header != NULL && header->cmsg_level == SOL_SOCKET && header->cmsg_type == SCM_RIGHTS && header->cmsg_len == CMSG_LEN(2 * sizeof(int)) &&
                  fds_got[0] == 5 && fds_got[1] == 6 && got.msg_controllen == CMSG_LEN(2 * sizeof(int)) && got.msg_flags == 0x8,
              "recvmsg: one SCM_RIGHTS message of the two that fit, msg_controllen within the buffer, MSG_CTRUNC said");
        receive_count = 0;
        receive_said = 0;
        got.msg_control = NULL;
        got.msg_controllen = 4;
        taaj_errno = 0;
        check(taaj_recvmsg(udp, &got, 0) == -1 && taaj_errno == EFAULT, "recvmsg: a length of control data and none there: EFAULT");
        close(udp);
    }
    {
        double mine[3] = {-1, -1, -1}, theirs[3];
        check(taaj_getloadavg(mine, 3) == 3 && getloadavg(theirs, 3) == 3, "getloadavg reads three");
        for (int i = 0; i < 3; i++)
            check(mine[i] >= 0 && mine[i] - theirs[i] < 2 && theirs[i] - mine[i] < 2, "getloadavg says what the host's does");
        double one[3] = {-1, -1, -1};
        check(taaj_getloadavg(one, 1) == 1 && one[1] == -1, "getloadavg(loads, 1) fills one");
        check(taaj_getloadavg(one, 0) == 0, "getloadavg(loads, 0) is 0");
    }
    {
        /* No pseudo-terminals and no FIFOs here (libc-gaps-1): each
         * fails, with the errno POSIX gives for why. */
        taaj_errno = 0;
        check(taaj_posix_openpt(O_RDWR | O_NOCTTY) == -1 && taaj_errno == ENOSYS, "posix_openpt: ENOSYS, no pseudo-terminals");
        taaj_errno = 0;
        check(taaj_posix_openpt(O_RDWR | O_APPEND) == -1 && taaj_errno == EINVAL, "posix_openpt of a flag POSIX has not: EINVAL");
        taaj_errno = 0;
        check(taaj_grantpt(0) == -1 && taaj_errno == EINVAL, "grantpt of a descriptor that is no master: EINVAL");
        taaj_errno = 0;
        check(taaj_unlockpt(0) == -1 && taaj_errno == EINVAL, "unlockpt of a descriptor that is no master: EINVAL");
        taaj_errno = 0;
        check(taaj_grantpt(4000) == -1 && taaj_errno == EBADF && taaj_unlockpt(-1) == -1 && taaj_errno == EBADF,
              "grantpt and unlockpt of no descriptor: EBADF");
        taaj_errno = 0;
        check(taaj_mkfifo("/tmp", 0600) == -1 && taaj_errno == EEXIST, "mkfifo of a name taken: EEXIST");
        taaj_errno = 0;
        check(taaj_mkfifo("/tmp/no-such-fifo-libc-gaps", 0600) == -1 && taaj_errno == ENOSYS, "mkfifo of a free name: ENOSYS");
        check(access("/tmp/no-such-fifo-libc-gaps", F_OK) == -1, "and nothing was made");
        taaj_errno = 0;
        check(taaj_mkfifo("/etc/passwd/fifo", 0600) == -1 && taaj_errno == ENOTDIR, "mkfifo under a file: ENOTDIR");
        taaj_errno = 0;
        check(taaj_mkfifo("/tmp/no-such-dir-libc-gaps/fifo", 0600) == -1 && taaj_errno == ENOENT,
              "mkfifo in a directory not there: ENOENT, not ENOSYS");
        taaj_errno = 0;
        check(taaj_mkfifo("", 0600) == -1 && taaj_errno == ENOENT, "mkfifo of \"\": ENOENT");
    }
    environment();
    if (failures) {
        printf("unix: %d of %d checks failed\n", failures, checks);
        return 1;
    }
    printf("unix: %d checks, all the same as the host's or as POSIX says\n", checks);
    return 0;
}
