/* unix.c - the parts of a Unix C library that make needs and that are
 * plain C over the rest of this one: basename and dirname (libgen.h),
 * getopt (unistd.h), the environment (stdlib.h), fnmatch (fnmatch.h)
 * and glob (glob.h); and popen and pclose (stdio.h), around spawn.rs. */

#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <fnmatch.h>
#include <getopt.h>
#include <glob.h>
#include <libgen.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <stdarg.h>
#include <unistd.h>

/* ---- libgen.h ------------------------------------------------------ */

/* The last name in a path, trailing slashes dropped: "a/b/" is "b",
 * "/" is "/", "" or NULL is ".". Changes the path in place, as POSIX
 * allows. */
char *basename(char *path)
{
    static char dot[] = ".";
    if (path == NULL || *path == '\0')
        return dot;
    size_t end = strlen(path);
    while (end > 1 && path[end - 1] == '/')
        path[--end] = '\0';
    if (end == 1 && path[0] == '/')
        return path;
    char *last = strrchr(path, '/');
    return last ? last + 1 : path;
}

/* All but the last name: "a/b" is "a", "/a" is "/", "a" is ".". In
 * place, too. */
char *dirname(char *path)
{
    static char dot[] = ".";
    static char root[] = "/";
    if (path == NULL || *path == '\0')
        return dot;
    size_t end = strlen(path);
    while (end > 1 && path[end - 1] == '/')
        end--;
    while (end > 0 && path[end - 1] != '/')
        end--;
    if (end == 0)
        return dot;
    while (end > 1 && path[end - 1] == '/')
        end--;
    if (end == 1 && path[0] == '/')
        return root;
    path[end] = '\0';
    return path;
}

/* ---- getopt -------------------------------------------------------- */

char *optarg;
int optind = 1, opterr = 1, optopt;
/* Where in argv[optind] the next option letter is: options can be
 * grouped, "-ab". */
static int letter = 1;

/* The options in argv, one per call, as POSIX says: it stops at the
 * first word that is not an option, or at "--". An optstring starting
 * with ':' reports a missing argument as ':' and prints nothing; a '+'
 * at the start (what GNU's getopt is told not to reorder by) is skipped:
 * this one never reorders. optind = 0 starts again from the first
 * argument, as GNU's does. */
int getopt(int argc, char *const argv[], const char *optstring)
{
    if (optind == 0) {
        optind = 1;
        letter = 1;
    }
    if (*optstring == '+')
        optstring++;
    int quiet = *optstring == ':';
    if (optind >= argc || argv[optind] == NULL || argv[optind][0] != '-' || argv[optind][1] == '\0')
        return -1;
    if (strcmp(argv[optind], "--") == 0) {
        optind++;
        return -1;
    }
    char c = argv[optind][letter];
    const char *at = c == ':' ? NULL : strchr(optstring, c);
    optopt = c;
    if (argv[optind][++letter] == '\0') {
        optind++;
        letter = 1;
    }
    if (at == NULL) {
        if (opterr && !quiet)
            fprintf(stderr, "%s: unknown option -%c\n", argv[0], c);
        return '?';
    }
    if (at[1] == ':') {
        if (letter > 1) {
            /* The rest of this word is the argument: "-ofile". */
            optarg = &argv[optind][letter];
            optind++;
            letter = 1;
        } else if (optind < argc) {
            optarg = argv[optind++];
        } else {
            if (opterr && !quiet)
                fprintf(stderr, "%s: option -%c needs an argument\n", argv[0], c);
            return quiet ? ':' : '?';
        }
    }
    return c;
}

/* ---- getopt_long (getopt.h) ----------------------------------------- */

/* The long option in word (its "--" or "-" taken off), as getopt_long
 * says; -2 if only_letters and no long option has that name, so that
 * the word is letters. */
static int long_option(int argc, char *const argv[], const char *word, int quiet,
                       const struct option *longopts, int *longindex, int only)
{
    const char *equals = strchr(word, '=');
    size_t length = equals ? (size_t)(equals - word) : strlen(word);
    int found = -1, exact = 0, ambiguous = 0;
    for (int n = 0; longopts[n].name != NULL; n++) {
        if (strncmp(longopts[n].name, word, length) != 0)
            continue;
        if (strlen(longopts[n].name) == length) {
            found = n;
            exact = 1;
            break;
        }
        if (found < 0)
            found = n;
        else if (longopts[n].has_arg != longopts[found].has_arg || longopts[n].flag != longopts[found].flag
                 || longopts[n].val != longopts[found].val)
            ambiguous = 1;
    }
    if (found < 0 || (ambiguous && !exact)) {
        if (only)
            return -2;
        optind++;
        optopt = 0;
        if (opterr && !quiet)
            fprintf(stderr, "%s: %s option --%.*s\n", argv[0], found < 0 ? "unknown" : "ambiguous", (int)length, word);
        return '?';
    }
    const struct option *o = &longopts[found];
    optind++;
    optarg = NULL;
    if (equals != NULL) {
        if (o->has_arg == no_argument) {
            optopt = o->flag ? 0 : o->val;
            if (opterr && !quiet)
                fprintf(stderr, "%s: option --%s takes no argument\n", argv[0], o->name);
            return '?';
        }
        optarg = (char *)equals + 1;
    } else if (o->has_arg == required_argument) {
        if (optind < argc && argv[optind] != NULL) {
            optarg = argv[optind++];
        } else {
            optopt = o->flag ? 0 : o->val;
            if (opterr && !quiet)
                fprintf(stderr, "%s: option --%s needs an argument\n", argv[0], o->name);
            return quiet ? ':' : '?';
        }
    }
    if (longindex != NULL)
        *longindex = found;
    if (o->flag != NULL) {
        *o->flag = o->val;
        return 0;
    }
    return o->val;
}

static int getopt_long_either(int argc, char *const argv[], const char *optstring,
                              const struct option *longopts, int *longindex, int only)
{
    if (optind == 0) {
        optind = 1;
        letter = 1;
    }
    const char *letters = optstring;
    if (*letters == '+')
        letters++;
    int quiet = *letters == ':';
    /* A word's first option (not the middle of "-ab"): a long one? */
    if (letter == 1 && longopts != NULL && optind < argc && argv[optind] != NULL && argv[optind][0] == '-') {
        const char *word = argv[optind];
        if (word[1] == '-' && word[2] != '\0')
            return long_option(argc, argv, word + 2, quiet, longopts, longindex, 0);
        /* getopt_long_only: "-name" - but "-x", a letter optstring
         * has, stays that letter (as glibc's). */
        if (only && word[1] != '-' && word[1] != '\0' && (word[2] != '\0' || strchr(letters, word[1]) == NULL)) {
            int c = long_option(argc, argv, word + 1, quiet, longopts, longindex, 1);
            if (c != -2)
                return c;
        }
    }
    return getopt(argc, argv, optstring);
}

int getopt_long(int argc, char *const argv[], const char *optstring, const struct option *longopts, int *longindex)
{
    return getopt_long_either(argc, argv, optstring, longopts, longindex, 0);
}

int getopt_long_only(int argc, char *const argv[], const char *optstring, const struct option *longopts, int *longindex)
{
    return getopt_long_either(argc, argv, optstring, longopts, longindex, 1);
}

/* ---- getloadavg (stdlib.h) ------------------------------------------ */

/* The load averages - over 1, 5 and 15 minutes - as /proc/loadavg says
 * them (Linux's format, the first three numbers), up to n of them; how
 * many, or -1 where there is no such file. */
int getloadavg(double loads[], int n)
{
    if (n < 0)
        return -1;
    FILE *file = fopen("/proc/loadavg", "r");
    if (file == NULL)
        return -1;
    double read[3];
    int got = fscanf(file, "%lf %lf %lf", &read[0], &read[1], &read[2]);
    fclose(file);
    if (got != 3)
        return -1;
    if (n > 3)
        n = 3;
    for (int i = 0; i < n; i++)
        loads[i] = read[i];
    return n;
}

/* ---- scandir, alphasort (dirent.h) ---------------------------------- */

int alphasort(const struct dirent **a, const struct dirent **b)
{
    return strcmp((*a)->d_name, (*b)->d_name);
}

int scandir(const char *path, struct dirent ***list, int (*keep)(const struct dirent *),
            int (*order)(const struct dirent **, const struct dirent **))
{
    DIR *dir = opendir(path);
    if (dir == NULL)
        return -1;
    struct dirent **entries = NULL;
    size_t count = 0, room = 0;
    struct dirent *entry;
    int failed = 0;
    errno = 0;
    while ((entry = readdir(dir)) != NULL) {
        if (keep != NULL && !keep(entry))
            continue;
        if (count == room) {
            size_t more = room ? room * 2 : 16;
            struct dirent **grown = realloc(entries, more * sizeof *entries);
            if (grown == NULL) {
                failed = ENOMEM;
                break;
            }
            entries = grown;
            room = more;
        }
        struct dirent *copy = malloc(sizeof *copy);
        if (copy == NULL) {
            failed = ENOMEM;
            break;
        }
        memcpy(copy, entry, sizeof *copy);
        entries[count++] = copy;
        errno = 0;
    }
    if (!failed && errno != 0)
        failed = errno;
    closedir(dir);
    if (failed) {
        while (count > 0)
            free(entries[--count]);
        free(entries);
        errno = failed;
        return -1;
    }
    if (order != NULL && count > 1)
        qsort(entries, count, sizeof *entries, (int (*)(const void *, const void *))order);
    *list = entries;
    return (int)count;
}

/* ---- sendmsg, recvmsg (sys/socket.h; socketpair is sockets.rs's) ---- */

/* The bytes of a message's iovecs, how many in all; -1 if they add up
 * past what a ssize_t says. */
static long message_length(const struct msghdr *message)
{
    size_t total = 0;
    for (size_t i = 0; i < message->msg_iovlen; i++) {
        if (message->msg_iov[i].iov_len > (size_t)0x7fffffffffffffffL - total)
            return -1;
        total += message->msg_iov[i].iov_len;
    }
    return (long)total;
}

/* libc/src/sockets.rs: a record carrying descriptors, sent; one
 * received with its descriptors numbered (webkit-1, design webkit.md
 * §10). */
ssize_t __taaj_sendmsg(int socket, const void *buffer, size_t count, int flags, const void *address,
                       socklen_t length, const int *fds, size_t fd_count, int bad);
ssize_t __taaj_recvmsg(int socket, void *buffer, size_t count, int flags, void *address, socklen_t *length,
                       int *fds, size_t room, size_t *received, int *said);

/* The most descriptors one message carries (abi::MESSAGE_HANDLES_MAX). */
#define RIGHTS_MAX 8

/* The descriptors of a message's control data, SCM_RIGHTS's, in fds (up
 * to RIGHTS_MAX of them) and how many in all in *count - past RIGHTS_MAX
 * too, so that sockets.rs says ETOOMANYREFS. 0, or EINVAL for control
 * data that is not well formed: a header past the buffer's end or
 * shorter than itself, or one that is not SOL_SOCKET's SCM_RIGHTS (no
 * credentials: the kernel does not say who sent a message). Bytes after
 * the last header too few for one are not looked at, as on Linux. */
static int rights_of(const struct msghdr *message, int fds[RIGHTS_MAX], size_t *count)
{
    *count = 0;
    if (message->msg_control == NULL)
        return EFAULT;
    const unsigned char *control = message->msg_control;
    size_t at = 0;
    while (message->msg_controllen - at >= sizeof(struct cmsghdr)) {
        struct cmsghdr header;
        memcpy(&header, control + at, sizeof header);
        if (header.cmsg_len < CMSG_LEN(0) || header.cmsg_len > message->msg_controllen - at)
            return EINVAL;
        if (header.cmsg_level != SOL_SOCKET || header.cmsg_type != SCM_RIGHTS)
            return EINVAL;
        size_t here = (header.cmsg_len - CMSG_LEN(0)) / sizeof(int);
        for (size_t i = 0; i < here; i++, (*count)++)
            if (*count < RIGHTS_MAX)
                memcpy(&fds[*count], control + at + CMSG_LEN(0) + i * sizeof(int), sizeof(int));
        size_t step = CMSG_ALIGN(header.cmsg_len);
        if (step > message->msg_controllen - at)
            break;
        at += step;
    }
    return 0;
}

/* sendto with the bytes gathered from the iovecs: one datagram, or one
 * write to a stream. With control data - SCM_RIGHTS, on a
 * SOCK_SEQPACKET pair's end - one record carrying the descriptors
 * (sockets.rs's __taaj_sendmsg); control data on any other socket is
 * EOPNOTSUPP, even when it is not well formed (sockets.rs decides which:
 * `bad`, rights_of's errno, says only on a SOCK_SEQPACKET pair's end). */
ssize_t sendmsg(int socket, const struct msghdr *message, int flags)
{
    long total = message_length(message);
    if (total < 0 || message->msg_iovlen > IOV_MAX) {
        errno = EINVAL;
        return -1;
    }
    int fds[RIGHTS_MAX];
    size_t fd_count = 0;
    int rights = message->msg_controllen != 0;
    int bad = rights ? rights_of(message, fds, &fd_count) : 0;
    if (message->msg_iovlen <= 1) {
        const void *bytes = message->msg_iovlen ? message->msg_iov[0].iov_base : "";
        size_t count = message->msg_iovlen ? message->msg_iov[0].iov_len : 0;
        if (rights)
            return __taaj_sendmsg(socket, bytes, count, flags, message->msg_name, message->msg_namelen, fds, fd_count, bad);
        return sendto(socket, bytes, count, flags, message->msg_name, message->msg_namelen);
    }
    char *all = malloc(total ? (size_t)total : 1);
    if (all == NULL) {
        errno = ENOMEM;
        return -1;
    }
    size_t at = 0;
    for (size_t i = 0; i < message->msg_iovlen; i++) {
        if (message->msg_iov[i].iov_len)
            memcpy(all + at, message->msg_iov[i].iov_base, message->msg_iov[i].iov_len);
        at += message->msg_iov[i].iov_len;
    }
    ssize_t sent = rights ? __taaj_sendmsg(socket, all, (size_t)total, flags, message->msg_name, message->msg_namelen, fds, fd_count, bad)
                          : sendto(socket, all, (size_t)total, flags, message->msg_name, message->msg_namelen);
    int error = errno;
    free(all);
    errno = error;
    return sent;
}

/* recvfrom into one buffer, then spread over the iovecs in turn. On a
 * SOCK_SEQPACKET pair's end, one record and its descriptors, given as
 * one SCM_RIGHTS message in the control buffer - as many as it holds
 * (Linux's count: what follows a struct cmsghdr), the rest closed and
 * MSG_CTRUNC said; msg_controllen then the bytes used, 0 for none. A
 * record longer than the iovecs is cut, MSG_TRUNC. Flags: MSG_DONTWAIT,
 * MSG_NOSIGNAL (nothing on a receive) and MSG_CMSG_CLOEXEC. */
ssize_t recvmsg(int socket, struct msghdr *message, int flags)
{
    long total = message_length(message);
    if (total < 0 || message->msg_iovlen > IOV_MAX) {
        errno = EINVAL;
        return -1;
    }
    if (message->msg_control == NULL && message->msg_controllen != 0) {
        errno = EFAULT;
        return -1;
    }
    size_t room = 0;
    if (message->msg_controllen > sizeof(struct cmsghdr))
        room = (message->msg_controllen - sizeof(struct cmsghdr)) / sizeof(int);
    if (room > RIGHTS_MAX)
        room = RIGHTS_MAX;
    socklen_t *name_length = message->msg_name ? &message->msg_namelen : NULL;
    int fds[RIGHTS_MAX];
    size_t received = 0;
    int said = 0;
    ssize_t got;
    char *all = NULL;
    if (message->msg_iovlen <= 1) {
        void *bytes = message->msg_iovlen ? message->msg_iov[0].iov_base : NULL;
        size_t count = message->msg_iovlen ? message->msg_iov[0].iov_len : 0;
        got = __taaj_recvmsg(socket, bytes, count, flags, message->msg_name, name_length, fds, room, &received, &said);
    } else {
        all = malloc(total ? (size_t)total : 1);
        if (all == NULL) {
            errno = ENOMEM;
            return -1;
        }
        got = __taaj_recvmsg(socket, all, (size_t)total, flags, message->msg_name, name_length, fds, room, &received, &said);
        size_t at = 0;
        for (size_t i = 0; got > 0 && i < message->msg_iovlen && at < (size_t)got; i++) {
            size_t part = message->msg_iov[i].iov_len;
            if (part > (size_t)got - at)
                part = (size_t)got - at;
            if (part)
                memcpy(message->msg_iov[i].iov_base, all + at, part);
            at += part;
        }
        int error = errno;
        free(all);
        errno = error;
    }
    if (got < 0)
        return got;
    message->msg_flags = said;
    if (received == 0) {
        message->msg_controllen = 0;
        return got;
    }
    struct cmsghdr header = {.cmsg_len = CMSG_LEN(received * sizeof(int)), .cmsg_level = SOL_SOCKET, .cmsg_type = SCM_RIGHTS};
    unsigned char *control = message->msg_control;
    memcpy(control, &header, sizeof header);
    memcpy(control + CMSG_LEN(0), fds, received * sizeof(int));
    size_t used = CMSG_SPACE(received * sizeof(int));
    message->msg_controllen = used < message->msg_controllen ? used : message->msg_controllen;
    return got;
}

/* ---- the environment ----------------------------------------------- */

/* A program starts with what the program that started it passed
 * (posix_spawn's envp, or environ for system and popen: libc/src/
 * spawn.rs); one the shell started, with none. The library's start
 * (libc/src/lib.rs) points environ at an array of its own before main.
 * What a program sets, it finds again, and passes on. */
static char *empty[] = {NULL};
char **environ = empty;
/* Whether environ is this library's own array, made with malloc. */
static int owned;
static size_t count;

/* The entry for name, as an index into environ, or -1. */
static long find(const char *name, size_t length)
{
    for (size_t n = 0; environ[n] != NULL; n++)
        if (strncmp(environ[n], name, length) == 0 && environ[n][length] == '=')
            return (long)n;
    return -1;
}

char *getenv(const char *name)
{
    size_t length = strlen(name);
    long at = find(name, length);
    return at < 0 ? NULL : environ[at] + length + 1;
}

/* Puts entry ("NAME=value") in, in place of the one for the same name,
 * keeping environ's array as this library's own. */
static int put_entry(char *entry, size_t name_length)
{
    long at = find(entry, name_length);
    if (at >= 0) {
        environ[at] = entry;
        return 0;
    }
    if (!owned) {
        size_t n = 0;
        while (environ[n] != NULL)
            n++;
        char **copy = malloc((n + 1) * sizeof *copy);
        if (copy == NULL)
            return -1;
        memcpy(copy, environ, (n + 1) * sizeof *copy);
        environ = copy;
        count = n;
        owned = 1;
    }
    char **grown = realloc(environ, (count + 2) * sizeof *grown);
    if (grown == NULL)
        return -1;
    environ = grown;
    environ[count++] = entry;
    environ[count] = NULL;
    return 0;
}

static int bad_name(const char *name)
{
    if (name == NULL || *name == '\0' || strchr(name, '=') != NULL) {
        errno = EINVAL;
        return 1;
    }
    return 0;
}

/* Every variable gone (J86). The strings are not freed, as unsetenv
 * leaves them: getenv may have handed one out. */
int clearenv(void)
{
    environ = empty;
    owned = 0;
    count = 0;
    return 0;
}

/* Sets name to value; with overwrite 0, only if it is not set. The
 * strings are copied. (An entry replaced is not freed: getenv may have
 * handed it out.) */
int setenv(const char *name, const char *value, int overwrite)
{
    if (bad_name(name))
        return -1;
    size_t length = strlen(name);
    if (!overwrite && find(name, length) >= 0)
        return 0;
    char *entry = malloc(length + strlen(value) + 2);
    if (entry == NULL) {
        errno = ENOMEM;
        return -1;
    }
    memcpy(entry, name, length);
    entry[length] = '=';
    strcpy(entry + length + 1, value);
    if (put_entry(entry, length) != 0) {
        free(entry);
        errno = ENOMEM;
        return -1;
    }
    return 0;
}

int unsetenv(const char *name)
{
    if (bad_name(name))
        return -1;
    long at;
    while ((at = find(name, strlen(name))) >= 0) {
        size_t n = (size_t)at;
        do {
            environ[n] = environ[n + 1];
        } while (environ[n++] != NULL);
        if (owned)
            count--;
    }
    return 0;
}

/* Puts "NAME=value" itself in, not a copy: changing the string later
 * changes the variable, as POSIX says. */
int putenv(char *entry)
{
    char *equals = strchr(entry, '=');
    if (equals == NULL || equals == entry) {
        errno = EINVAL;
        return -1;
    }
    if (put_entry(entry, (size_t)(equals - entry)) != 0) {
        errno = ENOMEM;
        return -1;
    }
    return 0;
}

/* ---- fnmatch -------------------------------------------------------- */

/* Whether c is in the bracket expression at *pattern (just past '['),
 * and where it ends: *pattern is left past its ']'. -1 if it does not
 * end - then '[' is taken as itself. */
/* Whether c is in the class named by the `length` bytes at name
 * ("alpha" of "[:alpha:]"); -1 for a name POSIX does not give. */
static int in_class(const char *name, size_t length, char c)
{
    static const struct {
        const char *name;
        int (*test)(int);
    } classes[] = {
        {"alnum", isalnum}, {"alpha", isalpha}, {"blank", isblank}, {"cntrl", iscntrl},
        {"digit", isdigit}, {"graph", isgraph}, {"lower", islower}, {"print", isprint},
        {"punct", ispunct}, {"space", isspace}, {"upper", isupper}, {"xdigit", isxdigit},
    };
    for (size_t n = 0; n < sizeof classes / sizeof classes[0]; n++)
        if (strlen(classes[n].name) == length && memcmp(classes[n].name, name, length) == 0)
            return classes[n].test((unsigned char)c) != 0;
    return -1;
}

static int bracket(const char **pattern, char c, int flags)
{
    const char *p = *pattern;
    int negate = *p == '!' || *p == '^';
    if (negate)
        p++;
    int found = 0;
    int first = 1;
    while (*p != ']' || first) {
        if (*p == '\0')
            return -1;
        /* A character class, "[:alpha:]" (libc-conf-1): one of POSIX's
         * twelve names, else the bracket is no bracket (as glibc). */
        const char *end = p + 2;
        if (p[0] == '[' && p[1] == ':')
            while (*end != '\0' && !(end[0] == ':' && end[1] == ']'))
                end++;
        /* "[:" with no ":]" after it is no class: its '[' a character. */
        if (p[0] == '[' && p[1] == ':' && *end != '\0') {
            const char *name = p + 2;
            int in = in_class(name, (size_t)(end - name), c);
            if (in < 0)
                return -1;
            if (in)
                found = 1;
            p = end + 2;
            first = 0;
            continue;
        }
        char low = *p++;
        if (low == '\\' && !(flags & FNM_NOESCAPE) && *p != '\0')
            low = *p++;
        char high = low;
        if (*p == '-' && p[1] != ']' && p[1] != '\0') {
            high = p[1];
            p += 2;
            if (high == '\\' && !(flags & FNM_NOESCAPE) && *p != '\0')
                high = *p++;
        }
        if (c >= low && c <= high)
            found = 1;
        first = 0;
    }
    *pattern = p + 1;
    return found != negate;
}

static int match(const char *pattern, const char *string, const char *start, int flags)
{
    for (;;) {
        char p = *pattern++;
        char c = *string;
        /* A leading period (of the name, or after a slash with
         * FNM_PATHNAME) matches only a period in the pattern. */
        int leading_period = c == '.' && (flags & FNM_PERIOD) &&
                             (string == start || ((flags & FNM_PATHNAME) && string[-1] == '/'));
        switch (p) {
        case '\0':
            return c == '\0' ? 0 : FNM_NOMATCH;
        case '?':
            if (c == '\0' || leading_period || ((flags & FNM_PATHNAME) && c == '/'))
                return FNM_NOMATCH;
            string++;
            break;
        case '*':
            if (leading_period)
                return FNM_NOMATCH;
            while (*pattern == '*')
                pattern++;
            for (const char *s = string;; s++) {
                if (match(pattern, s, start, flags) == 0)
                    return 0;
                if (*s == '\0' || ((flags & FNM_PATHNAME) && *s == '/'))
                    return FNM_NOMATCH;
            }
        case '[': {
            if (c == '\0' || leading_period || ((flags & FNM_PATHNAME) && c == '/'))
                return FNM_NOMATCH;
            const char *after = pattern;
            int in = bracket(&after, c, flags);
            if (in < 0) {
                if (c != '[')
                    return FNM_NOMATCH;
            } else {
                if (!in)
                    return FNM_NOMATCH;
                pattern = after;
            }
            string++;
            break;
        }
        case '\\':
            if (!(flags & FNM_NOESCAPE)) {
                /* A backslash at the end escapes nothing: no match, as
                 * glibc and musl say (POSIX leaves it open). */
                if (*pattern == '\0')
                    return FNM_NOMATCH;
                p = *pattern++;
            }
            /* fall through */
        default:
            if (c != p)
                return FNM_NOMATCH;
            string++;
            break;
        }
    }
}

/* Whether string matches the shell wildcard pattern: 0, or FNM_NOMATCH.
 * FNM_PATHNAME, FNM_PERIOD and FNM_NOESCAPE as POSIX says; character
 * classes ("[[:digit:]]") but not collating symbols or equivalence
 * classes ("[[.a.]]", "[[=a=]]": only the C locale's characters here). */
int fnmatch(const char *pattern, const char *string, int flags)
{
    return match(pattern, string, string, flags);
}

/* ---- glob ------------------------------------------------------------ */

static int has_wildcard(const char *s, size_t length, int flags)
{
    for (size_t n = 0; n < length; n++) {
        if (s[n] == '\\' && !(flags & GLOB_NOESCAPE)) {
            n++;
        } else if (s[n] == '*' || s[n] == '?' || s[n] == '[') {
            return 1;
        }
    }
    return 0;
}

static int add_path(glob_t *found, const char *path)
{
    char **grown = realloc(found->gl_pathv, (found->gl_offs + found->gl_pathc + 2) * sizeof *grown);
    if (grown == NULL)
        return GLOB_NOSPACE;
    found->gl_pathv = grown;
    char *copy = strdup(path);
    if (copy == NULL)
        return GLOB_NOSPACE;
    grown[found->gl_offs + found->gl_pathc++] = copy;
    grown[found->gl_offs + found->gl_pathc] = NULL;
    return 0;
}

/* The paths matching rest (what is left of the pattern), in the
 * directory prefix (which ends in '/', or is ""). */
static int expand(const char *prefix, const char *rest, int flags, glob_t *found)
{
    while (*rest == '/')
        rest++;
    const char *slash = strchr(rest, '/');
    size_t length = slash ? (size_t)(slash - rest) : strlen(rest);
    char *name = malloc(length + 1);
    if (name == NULL)
        return GLOB_NOSPACE;
    memcpy(name, rest, length);
    name[length] = '\0';
    size_t room = strlen(prefix) + 300;
    char *path = malloc(room + length);
    if (path == NULL) {
        free(name);
        return GLOB_NOSPACE;
    }
    int result = 0;
    if (!has_wildcard(rest, length, flags)) {
        /* A plain name: there or not, without reading the directory
         * (backslashes taken out). */
        char *s = name, *d = name;
        for (; *s; s++) {
            if (*s == '\\' && !(flags & GLOB_NOESCAPE) && s[1] != '\0')
                s++;
            *d++ = *s;
        }
        *d = '\0';
        snprintf(path, room + length, "%s%s", prefix, name);
        struct stat status;
        if (stat(path, &status) == 0) {
            if (slash == NULL) {
                if ((flags & GLOB_MARK) && S_ISDIR(status.st_mode))
                    strcat(path, "/");
                result = add_path(found, path);
            } else if (S_ISDIR(status.st_mode)) {
                strcat(path, "/");
                result = expand(path, slash, flags, found);
            }
        }
    } else {
        DIR *dir = opendir(*prefix ? prefix : ".");
        if (dir == NULL) {
            result = (flags & GLOB_ERR) ? GLOB_ABORTED : 0;
        } else {
            int match_flags = FNM_PERIOD | ((flags & GLOB_NOESCAPE) ? FNM_NOESCAPE : 0);
            for (struct dirent *entry; result == 0 && (entry = readdir(dir)) != NULL;) {
                if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0)
                    continue;
                if (fnmatch(name, entry->d_name, match_flags) != 0)
                    continue;
                snprintf(path, room + length, "%s%s", prefix, entry->d_name);
                int is_dir = entry->d_type == DT_DIR;
                if (slash == NULL) {
                    if ((flags & GLOB_MARK) && is_dir)
                        strcat(path, "/");
                    result = add_path(found, path);
                } else if (is_dir) {
                    strcat(path, "/");
                    result = expand(path, slash, flags, found);
                }
            }
            closedir(dir);
        }
    }
    free(path);
    free(name);
    return result;
}

static int by_name(const void *a, const void *b)
{
    return strcmp(*(char *const *)a, *(char *const *)b);
}

/* The paths that match pattern, into *found: gl_pathc of them in
 * gl_pathv (after gl_offs nulls with GLOB_DOOFFS), sorted unless
 * GLOB_NOSORT. 0, or GLOB_NOMATCH (with GLOB_NOCHECK: the pattern
 * itself instead), GLOB_NOSPACE or GLOB_ABORTED. GLOB_ERR, GLOB_MARK,
 * GLOB_APPEND and GLOB_NOESCAPE as POSIX says; errfunc is not called. */
int glob(const char *pattern, int flags, int (*errfunc)(const char *, int), glob_t *found)
{
    (void)errfunc;
    if (!(flags & GLOB_APPEND)) {
        found->gl_pathc = 0;
        found->gl_pathv = NULL;
        if (!(flags & GLOB_DOOFFS))
            found->gl_offs = 0;
        size_t offs = found->gl_offs;
        found->gl_pathv = calloc(offs + 1, sizeof *found->gl_pathv);
        if (found->gl_pathv == NULL)
            return GLOB_NOSPACE;
    }
    size_t before = found->gl_pathc;
    int result = expand(*pattern == '/' ? "/" : "", pattern, flags, found);
    if (result != 0)
        return result;
    if (found->gl_pathc == before) {
        if (!(flags & GLOB_NOCHECK))
            return GLOB_NOMATCH;
        return add_path(found, pattern);
    }
    if (!(flags & GLOB_NOSORT))
        qsort(found->gl_pathv + found->gl_offs + before, found->gl_pathc - before, sizeof(char *), by_name);
    return 0;
}

void globfree(glob_t *found)
{
    if (found->gl_pathv != NULL) {
        for (size_t n = 0; n < found->gl_pathc; n++)
            free(found->gl_pathv[found->gl_offs + n]);
        free(found->gl_pathv);
    }
    found->gl_pathv = NULL;
    found->gl_pathc = 0;
}

/* ---- popen ----------------------------------------------------------- */

/* libc/src/spawn.rs: start the command with a pipe to it, and wait. */
int __taaj_popen(const char *command, int writing);
int __taaj_pclose(int fd);

FILE *popen(const char *command, const char *mode)
{
    if (command == NULL || mode == NULL || (mode[0] != 'r' && mode[0] != 'w')) {
        errno = EINVAL;
        return NULL;
    }
    int writing = mode[0] == 'w';
    int fd = __taaj_popen(command, writing);
    if (fd < 0)
        return NULL;
    FILE *stream = fdopen(fd, writing ? "w" : "r");
    if (stream == NULL) {
        int saved = errno;
        close(fd);
        __taaj_pclose(fd);
        errno = saved;
    }
    return stream;
}

int pclose(FILE *stream)
{
    if (stream == NULL) {
        errno = ECHILD;
        return -1;
    }
    /* Closed first: a command reading what this program wrote sees the
     * end, and can finish. */
    int fd = fileno(stream);
    fclose(stream);
    return __taaj_pclose(fd);
}

/* ---- execl, execlp, execle --------------------------------------------
 * The list forms of exec: the arguments one by one, ending in a null
 * pointer (execle's environment after it), gathered into an array for
 * the v forms (libc/src/spawn.rs).
 *
 * The va_list goes to the helpers as a pointer. Passed by value, it
 * would work on x86_64 only by accident: there va_list is an array, so
 * the helper's reads move the caller's list on too; on AArch64 it is a
 * struct, copied, and execle would then read its first argument again
 * where the environment should be. */

/* How many arguments up to and including the null: counted on a copy of
 * the list, since a va_list is read once. */
static size_t count_arguments(const char *first, va_list *list)
{
    va_list copy;
    va_copy(copy, *list);
    size_t n = 1;
    for (const char *a = first; a != NULL; a = va_arg(copy, const char *))
        n++;
    va_end(copy);
    return n;
}

/* The array: first, then the rest of *list up to its null (read), then
 * null. NULL with ENOMEM - the list read all the same. */
static char **gather(const char *first, va_list *list)
{
    char **argv = malloc(count_arguments(first, list) * sizeof(char *));
    size_t i = 0;
    for (const char *a = first; a != NULL; a = va_arg(*list, const char *))
        if (argv != NULL)
            argv[i++] = (char *)a;
    if (argv == NULL) {
        errno = ENOMEM;
        return NULL;
    }
    argv[i] = NULL;
    return argv;
}

int execl(const char *path, const char *argument, ...)
{
    va_list list;
    va_start(list, argument);
    char **argv = gather(argument, &list);
    va_end(list);
    if (argv == NULL)
        return -1;
    execv(path, argv);
    free(argv);
    return -1;
}

int execlp(const char *file, const char *argument, ...)
{
    va_list list;
    va_start(list, argument);
    char **argv = gather(argument, &list);
    va_end(list);
    if (argv == NULL)
        return -1;
    execvp(file, argv);
    free(argv);
    return -1;
}

int execle(const char *path, const char *argument, ...)
{
    va_list list;
    va_start(list, argument);
    char **argv = gather(argument, &list);
    /* gather read up to the null; the environment comes next. */
    char *const *environment = va_arg(list, char *const *);
    va_end(list);
    if (argv == NULL)
        return -1;
    execve(path, argv, environment);
    free(argv);
    return -1;
}

/* ---- terminals' names (cmake-2: libuv's tty.c) ---------------------- */

/* The one terminal a program here can have, by the one name libc knows
 * for it (descriptors.rs opens /dev/tty). */
int ttyname_r(int fd, char *name, size_t size)
{
    static const char tty[] = "/dev/tty";
    if (!isatty(fd))
        return errno == EBADF ? EBADF : ENOTTY;
    if (size < sizeof tty)
        return ERANGE;
    memcpy(name, tty, sizeof tty);
    return 0;
}

char *ttyname(int fd)
{
    static char name[16];
    int error = ttyname_r(fd, name, sizeof name);
    if (error) {
        errno = error;
        return NULL;
    }
    return name;
}

/* No pseudo-terminals here. */
char *ptsname(int fd)
{
    (void)fd;
    errno = ENOTTY;
    return NULL;
}

/* No pseudo-terminals here either way (libc-gaps-1, for LLDB): the
 * terminal is the one /dev/tty, and no service hands out pairs. So no
 * master is ever opened - posix_openpt fails with ENOSYS, "TheTaaJ does
 * not do that" (flags POSIX does not allow: EINVAL first, as anywhere) -
 * and no descriptor is a master: grantpt and unlockpt say EINVAL, POSIX's
 * "not a master pseudo-terminal", or EBADF for no descriptor at all. */
int posix_openpt(int flags)
{
    if (flags & ~(O_RDWR | O_NOCTTY | O_CLOEXEC)) {
        errno = EINVAL;
        return -1;
    }
    errno = ENOSYS;
    return -1;
}

static int not_a_master(int fd)
{
    errno = fcntl(fd, F_GETFD) == -1 ? EBADF : EINVAL;
    return -1;
}

int grantpt(int fd)
{
    return not_a_master(fd);
}

int unlockpt(int fd)
{
    return not_a_master(fd);
}

/* ---- FIFOs (libc-gaps-1, for LLDB) ---------------------------------- */

/* TheTaaJ's file systems keep no FIFOs (pipes are pipe()'s, unnamed):
 * a name that is taken is EEXIST, as POSIX says; a path that cannot be
 * there (ENOTDIR, ENAMETOOLONG, ELOOP) says so; any other, ENOSYS. */
int mkfifo(const char *path, mode_t mode)
{
    (void)mode;
    if (path == NULL || *path == '\0') {
        errno = ENOENT;
        return -1;
    }
    if (access(path, F_OK) == 0) {
        errno = EEXIST;
        return -1;
    }
    if (errno != ENOENT)
        return -1;
    /* The name is free: its directory must be there, or the answer is
     * that one's (ENOENT, ENOTDIR), as POSIX says; only then ENOSYS. */
    char parent[PATH_MAX];
    size_t length = strlen(path);
    if (length >= sizeof parent) {
        errno = ENAMETOOLONG;
        return -1;
    }
    memcpy(parent, path, length + 1);
    if (access(dirname(parent), F_OK) != 0)
        return -1;
    errno = ENOSYS;
    return -1;
}

/* mkfifoat (libc-conf-1): mkfifo, the path from the directory `dirfd`
 * is open on - the same answers, asked with fstatat. It and mknod are
 * weak, as posix.c's functions: a program's own wins. */
__attribute__((__weak__)) int mkfifoat(int dirfd, const char *path, mode_t mode)
{
    if (dirfd == AT_FDCWD || (path != NULL && path[0] == '/'))
        return mkfifo(path, mode);
    if (path == NULL || *path == '\0') {
        errno = ENOENT;
        return -1;
    }
    struct stat status;
    if (fstatat(dirfd, path, &status, AT_SYMLINK_NOFOLLOW) == 0) {
        errno = EEXIST;
        return -1;
    }
    if (errno != ENOENT)
        return -1;
    char parent[PATH_MAX];
    size_t length = strlen(path);
    if (length >= sizeof parent) {
        errno = ENAMETOOLONG;
        return -1;
    }
    memcpy(parent, path, length + 1);
    if (fstatat(dirfd, dirname(parent), &status, 0) != 0)
        return -1;
    errno = ENOSYS;
    return -1;
}

/* mknod: POSIX's one portable use, a FIFO (mkfifo's answer); the other
 * kinds - devices, and files made this way - need a privilege no
 * program has here: EPERM. */
__attribute__((__weak__)) int mknodat(int dirfd, const char *path, mode_t mode, dev_t device)
{
    if ((mode & S_IFMT) == S_IFIFO && device == 0)
        return mkfifoat(dirfd, path, mode & ~(mode_t)S_IFMT);
    errno = EPERM;
    return -1;
}

__attribute__((__weak__)) int mknod(const char *path, mode_t mode, dev_t device)
{
    return mknodat(AT_FDCWD, path, mode, device);
}
