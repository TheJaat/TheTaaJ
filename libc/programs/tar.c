/* tar - files kept together in one, and taken out again.
 *
 *   tar -c [-v] [-C DIR] -f ARCHIVE NAME...
 *   tar -x [-vO] [-C DIR] -f ARCHIVE [NAME...]
 *   tar -t [-v] -f ARCHIVE [NAME...]
 *
 * (or the letters together, as "tar cvf ARCHIVE NAME...").
 *   -c  make ARCHIVE of the files and directories named, and all in them
 *   -x  take out what is in it (with NAMEs, only those and what is under
 *       them), its directories made, modes and times as they were
 *   -t  list what is in it; with -v, as `ls -l` does
 *   -f  the archive; "-" is standard input or output
 *   -C  into DIR first
 *   -O  -x to standard output, not to files
 *   -v  each name as it is done
 *
 * The archive is POSIX's ustar, as GNU's tar writes it: 512-byte
 * blocks, the end two empty ones, the whole a multiple of 10240 bytes.
 * A name too long for ustar's 255 bytes gets a pax header ("path=").
 * Archives from elsewhere are read with their pax headers ("path",
 * "linkpath", "size", "mtime") and GNU's long names. Names are taken
 * without a first "/", and one with ".." in it is not taken out.
 * TheTaaJ's files are files and directories: links in an archive are
 * said so of and left, but a hard link to a file before it is a copy.
 *
 * The exit status is 0; 2 if anything went wrong, as GNU's.
 *
 * Standard C and POSIX only: the tools check holds it to GNU's tar,
 * each reading what the other writes (TheTaaJ J91). */

/* POSIX 2008: getline, getopt, strndup, fnmatch, posix_spawn and the rest. */
#define _POSIX_C_SOURCE 200809L

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

enum { BLOCK = 512, RECORD = 20 * BLOCK };

struct header {
    char name[100], mode[8], uid[8], gid[8], size[12], mtime[12], checksum[8], type;
    char linkname[100], magic[6], version[2], uname[32], gname[32], devmajor[8], devminor[8];
    char prefix[155], pad[12];
};

static char mode_letter;
static int verbose, to_stdout, status;
static const char *archive_name, *directory;
static FILE *archive;
static unsigned long long written; /* bytes, for the last record's padding */

static void no_memory(void)
{
    fprintf(stderr, "tar: out of memory\n");
    exit(2);
}

static void *grow(void *p, size_t size)
{
    if (!(p = realloc(p, size ? size : 1)))
        no_memory();
    return p;
}

/* ---- Writing ---- */

static void put_block(const void *block)
{
    if (fwrite(block, 1, BLOCK, archive) != BLOCK) {
        fprintf(stderr, "tar: %s: cannot write: %s\n", archive_name, strerror(errno));
        exit(2);
    }
    written += BLOCK;
}

static void octal(char *field, size_t size, unsigned long long value)
{
    /* size - 1 digits and a NUL, as GNU's. */
    snprintf(field, size, "%0*llo", (int)size - 1, value);
}

static void seal(struct header *h)
{
    memset(h->checksum, ' ', sizeof h->checksum);
    unsigned sum = 0;
    for (size_t i = 0; i < sizeof *h; i++)
        sum += ((unsigned char *)h)[i];
    snprintf(h->checksum, sizeof h->checksum, "%06o", sum);
    h->checksum[7] = ' ';
}

/* A pax header with the path, for a name ustar cannot hold. */
static void pax_path(const char *name)
{
    /* "LENGTH path=NAME\n", LENGTH counting itself. */
    size_t body = strlen(" path=\n") + strlen(name), length = body + 1;
    for (;;) {
        char digits[24];
        size_t n = body + (size_t)snprintf(digits, sizeof digits, "%zu", length);
        if (n == length)
            break;
        length = n;
    }
    char *record = grow(NULL, length + 1);
    snprintf(record, length + 1, "%zu path=%s\n", length, name);
    struct header h;
    memset(&h, 0, sizeof h);
    snprintf(h.name, sizeof h.name, "./PaxHeaders/%.80s", strrchr(name, '/') ? strrchr(name, '/') + 1 : name);
    octal(h.mode, sizeof h.mode, 0644);
    octal(h.uid, sizeof h.uid, 0);
    octal(h.gid, sizeof h.gid, 0);
    octal(h.size, sizeof h.size, length);
    octal(h.mtime, sizeof h.mtime, 0);
    h.type = 'x';
    memcpy(h.magic, "ustar", 6);
    memcpy(h.version, "00", 2);
    seal(&h);
    put_block(&h);
    for (size_t at = 0; at < length; at += BLOCK) {
        char block[BLOCK] = {0};
        memcpy(block, record + at, length - at < BLOCK ? length - at : BLOCK);
        put_block(block);
    }
    free(record);
}

static void put_header(const char *name, const struct stat *st, char type)
{
    struct header h;
    memset(&h, 0, sizeof h);
    size_t length = strlen(name);
    if (length <= sizeof h.name)
        memcpy(h.name, name, length);
    else {
        /* PREFIX/NAME: split at a / with at most 100 after and 155 before. */
        const char *cut = NULL;
        for (const char *p = name + length - 1; p > name; p--)
            if (*p == '/' && (size_t)(name + length - p - 1) <= sizeof h.name && (size_t)(p - name) <= sizeof h.prefix) {
                cut = p;
                break;
            }
        if (cut && cut[1]) {
            memcpy(h.prefix, name, (size_t)(cut - name));
            memcpy(h.name, cut + 1, length - (size_t)(cut - name) - 1);
        } else {
            pax_path(name);
            memcpy(h.name, name, sizeof h.name);
        }
    }
    octal(h.mode, sizeof h.mode, st->st_mode & 07777);
    octal(h.uid, sizeof h.uid, st->st_uid & 07777777);
    octal(h.gid, sizeof h.gid, st->st_gid & 07777777);
    octal(h.size, sizeof h.size, type == '0' ? (unsigned long long)st->st_size : 0);
    octal(h.mtime, sizeof h.mtime, (unsigned long long)st->st_mtime);
    h.type = type;
    memcpy(h.magic, "ustar", 6);
    memcpy(h.version, "00", 2);
    seal(&h);
    put_block(&h);
}

static void add(const char *name);

static int by_name(const void *a, const void *b)
{
    return strcmp(*(char *const *)a, *(char *const *)b);
}

static void add_directory(const char *name, const struct stat *st)
{
    size_t length = strlen(name);
    char *with_slash = grow(NULL, length + 2);
    snprintf(with_slash, length + 2, "%s%s", name, length && name[length - 1] == '/' ? "" : "/");
    const char *stored = with_slash;
    while (*stored == '/')
        stored++;
    if (*stored) {
        put_header(stored, st, '5');
        if (verbose)
            printf("%s\n", stored);
    }
    DIR *d = opendir(name);
    if (!d) {
        fprintf(stderr, "tar: %s: Cannot open: %s\n", name, strerror(errno));
        status = 2;
        free(with_slash);
        return;
    }
    /* In name order: the same archive whatever order the directory
     * gives them in. */
    char **names = NULL;
    size_t count = 0;
    struct dirent *e;
    while ((e = readdir(d))) {
        if (strcmp(e->d_name, ".") == 0 || strcmp(e->d_name, "..") == 0)
            continue;
        names = grow(names, (count + 1) * sizeof *names);
        if (!(names[count++] = strdup(e->d_name)))
            no_memory();
    }
    closedir(d);
    if (count)
        qsort(names, count, sizeof *names, by_name);
    for (size_t i = 0; i < count; i++) {
        size_t n = strlen(with_slash) + strlen(names[i]) + 1;
        char *path = grow(NULL, n);
        snprintf(path, n, "%s%s", with_slash, names[i]);
        add(path);
        free(path);
        free(names[i]);
    }
    free(names);
    free(with_slash);
}

static void add(const char *name)
{
    struct stat st;
    if (lstat(name, &st) != 0) {
        fprintf(stderr, "tar: %s: Cannot stat: %s\n", name, strerror(errno));
        status = 2;
        return;
    }
    /* Stored without a first /, as GNU's. */
    const char *stored = name;
    while (*stored == '/')
        stored++;
    if (stored != name) {
        static int said;
        if (!said++)
            fprintf(stderr, "tar: Removing leading `/' from member names\n");
    }
    if (S_ISDIR(st.st_mode)) {
        add_directory(name, &st);
        return;
    }
    if (!S_ISREG(st.st_mode)) {
        fprintf(stderr, "tar: %s: not a file or a directory; not dumped\n", name);
        status = 2;
        return;
    }
    FILE *f = fopen(name, "rb");
    if (!f) {
        fprintf(stderr, "tar: %s: Cannot open: %s\n", name, strerror(errno));
        status = 2;
        return;
    }
    put_header(*stored ? stored : name, &st, '0');
    if (verbose)
        printf("%s\n", stored);
    unsigned long long left = (unsigned long long)st.st_size;
    char block[BLOCK];
    while (left) {
        size_t want = left < BLOCK ? (size_t)left : BLOCK;
        memset(block, 0, sizeof block);
        size_t got = fread(block, 1, want, f);
        if (got < want) {
            /* It shrank: GNU's pads with zeros and says so. */
            fprintf(stderr, "tar: %s: File shrank by %llu bytes; padding with zeros\n", name, left - got);
            status = 2;
        }
        put_block(block);
        left -= want;
    }
    fclose(f);
}

static void create(char **names, int count)
{
    if (count == 0) {
        fprintf(stderr, "tar: Cowardly refusing to create an empty archive\n");
        exit(2);
    }
    for (int i = 0; i < count; i++)
        add(names[i]);
    char zero[BLOCK] = {0};
    put_block(zero);
    put_block(zero);
    while (written % RECORD)
        put_block(zero);
}

/* ---- Reading ---- */

static int get_block(void *block)
{
    size_t got = fread(block, 1, BLOCK, archive);
    if (got == BLOCK)
        return 1;
    if (got)
        fprintf(stderr, "tar: Unexpected EOF in archive\n"), status = 2;
    return 0;
}

static unsigned long long number_of(const char *field, size_t size)
{
    /* GNU's base-256: the first byte's top bit set. */
    if ((unsigned char)field[0] & 0x80) {
        unsigned long long n = (unsigned char)field[0] & 0x7f;
        for (size_t i = 1; i < size; i++)
            n = n << 8 | (unsigned char)field[i];
        return n;
    }
    unsigned long long n = 0;
    size_t i = 0;
    while (i < size && field[i] == ' ')
        i++;
    for (; i < size && field[i] >= '0' && field[i] <= '7'; i++)
        n = n * 8 + (unsigned long long)(field[i] - '0');
    return n;
}

static int sum_is_right(const struct header *h)
{
    unsigned sum = 0;
    int signed_sum = 0;
    for (size_t i = 0; i < sizeof *h; i++) {
        unsigned char c = (i >= 148 && i < 156) ? ' ' : ((const unsigned char *)h)[i];
        sum += c;
        signed_sum += (signed char)c;
    }
    unsigned long long want = number_of(h->checksum, sizeof h->checksum);
    return want == sum || (long long)want == signed_sum;
}

static int is_zero(const void *block)
{
    const unsigned char *b = block;
    for (int i = 0; i < BLOCK; i++)
        if (b[i])
            return 0;
    return 1;
}

/* Reads `size` bytes of data into memory (pax headers, long names). */
static char *read_data(unsigned long long size)
{
    char *data = grow(NULL, (size_t)size + 1);
    char block[BLOCK];
    for (unsigned long long at = 0; at < size; at += BLOCK) {
        if (!get_block(block)) {
            fprintf(stderr, "tar: Unexpected EOF in archive\n");
            exit(2);
        }
        memcpy(data + at, block, size - at < BLOCK ? (size_t)(size - at) : BLOCK);
    }
    data[size] = 0;
    return data;
}

static void skip_data(unsigned long long size)
{
    char block[BLOCK];
    for (unsigned long long at = 0; at < size; at += BLOCK)
        if (!get_block(block)) {
            fprintf(stderr, "tar: Unexpected EOF in archive\n");
            exit(2);
        }
}

/* The NAMEs asked for, and whether each was found. */
static char **wanted;
static int wanted_count;
static char *found;

static int is_wanted(const char *name)
{
    if (!wanted_count)
        return 1;
    for (int i = 0; i < wanted_count; i++) {
        size_t n = strlen(wanted[i]);
        while (n > 1 && wanted[i][n - 1] == '/')
            n--;
        if (strncmp(name, wanted[i], n) == 0 && (name[n] == 0 || name[n] == '/')) {
            found[i] = 1;
            return 1;
        }
    }
    return 0;
}

static void mode_string(char *s, unsigned long long mode, char type)
{
    s[0] = type == '5' ? 'd' : type == '2' ? 'l' : type == '3' ? 'c' : type == '4' ? 'b' : type == '6' ? 'p' : type == '1' ? 'h' : '-';
    const char *letters = "rwxrwxrwx";
    for (int i = 0; i < 9; i++)
        s[1 + i] = (mode >> (8 - i)) & 1 ? letters[i] : '-';
    if (mode & 04000)
        s[3] = s[3] == 'x' ? 's' : 'S';
    if (mode & 02000)
        s[6] = s[6] == 'x' ? 's' : 'S';
    if (mode & 01000)
        s[9] = s[9] == 'x' ? 't' : 'T';
    s[10] = 0;
}

/* `tar -tv`'s line, as GNU's: its user and size columns grow to the
 * widest seen. */
static void list_long(const struct header *h, const char *name, const char *link, unsigned long long size, long long mtime)
{
    static int width = 19;
    char modes[11], user[40], group[40], length[32], when[32];
    unsigned long long mode = number_of(h->mode, sizeof h->mode);
    mode_string(modes, mode, h->type);
    if (h->uname[0])
        snprintf(user, sizeof user, "%.32s", h->uname);
    else
        snprintf(user, sizeof user, "%llu", number_of(h->uid, sizeof h->uid));
    if (h->gname[0])
        snprintf(group, sizeof group, "%.32s", h->gname);
    else
        snprintf(group, sizeof group, "%llu", number_of(h->gid, sizeof h->gid));
    snprintf(length, sizeof length, "%llu", size);
    time_t t = (time_t)mtime;
    struct tm tm;
    if (localtime_r(&t, &tm))
        strftime(when, sizeof when, "%Y-%m-%d %H:%M", &tm);
    else
        snprintf(when, sizeof when, "%lld", mtime);
    int pad = (int)(strlen(user) + 1 + strlen(group) + 1 + strlen(length));
    if (pad > width)
        width = pad;
    printf("%s %s/%s %*s %s %s", modes, user, group, width - pad + (int)strlen(length), length, when, name);
    if (h->type == '1')
        printf(" link to %s", link);
    else if (h->type == '2')
        printf(" -> %s", link);
    putchar('\n');
}

/* Makes the directories a path needs. */
static void make_parents(const char *path)
{
    char *copy = strdup(path);
    if (!copy)
        no_memory();
    for (char *p = copy + 1; *p; p++) {
        if (*p != '/')
            continue;
        *p = 0;
        mkdir(copy, 0777);
        *p = '/';
    }
    free(copy);
}

/* Directories' times, set at the end (what goes in them changes them). */
struct later {
    char *name;
    long long mtime;
    unsigned long long mode;
};
static struct later *laters;
static size_t later_count;

static void set_time(const char *name, long long mtime)
{
    struct timespec times[2];
    times[0].tv_sec = (time_t)mtime;
    times[0].tv_nsec = 0;
    times[1] = times[0];
    utimensat(AT_FDCWD, name, times, 0);
}

static void extract_file(const char *name, unsigned long long size, unsigned long long mode, long long mtime)
{
    FILE *f = stdout;
    if (!to_stdout) {
        make_parents(name);
        unlink(name);
        if (!(f = fopen(name, "wb"))) {
            fprintf(stderr, "tar: %s: Cannot open: %s\n", name, strerror(errno));
            status = 2;
            skip_data(size);
            return;
        }
    }
    char block[BLOCK];
    for (unsigned long long at = 0; at < size; at += BLOCK) {
        if (!get_block(block)) {
            fprintf(stderr, "tar: Unexpected EOF in archive\n");
            exit(2);
        }
        size_t n = size - at < BLOCK ? (size_t)(size - at) : BLOCK;
        if (fwrite(block, 1, n, f) != n) {
            fprintf(stderr, "tar: %s: Cannot write: %s\n", name, strerror(errno));
            status = 2;
        }
    }
    if (to_stdout)
        return;
    fclose(f);
    chmod(name, (mode_t)(mode & 07777));
    set_time(name, mtime);
}

/* A copy of a file taken out before: a hard link, on a system of no
 * links. */
static void extract_copy(const char *name, const char *from)
{
    FILE *in = fopen(from, "rb");
    if (!in) {
        fprintf(stderr, "tar: %s: Cannot hard link to `%s': %s\n", name, from, strerror(errno));
        status = 2;
        return;
    }
    make_parents(name);
    unlink(name);
    FILE *out = fopen(name, "wb");
    if (!out) {
        fprintf(stderr, "tar: %s: Cannot open: %s\n", name, strerror(errno));
        status = 2;
        fclose(in);
        return;
    }
    char buffer[4096];
    size_t n;
    while ((n = fread(buffer, 1, sizeof buffer, in)) > 0)
        fwrite(buffer, 1, n, out);
    fclose(in);
    fclose(out);
}

static int unsafe(const char *name)
{
    for (const char *p = name; *p;) {
        const char *end = strchr(p, '/');
        size_t n = end ? (size_t)(end - p) : strlen(p);
        if (n == 2 && p[0] == '.' && p[1] == '.')
            return 1;
        p += n;
        while (*p == '/')
            p++;
    }
    return 0;
}

static void read_archive(void)
{
    struct header h;
    char *long_name = NULL, *long_link = NULL;
    unsigned long long pax_size = 0;
    long long pax_mtime = -1;
    int have_pax_size = 0, zeros = 0;
    while (get_block(&h)) {
        if (is_zero(&h)) {
            /* Two empty blocks end it; GNU's reads on past one. */
            if (++zeros == 2)
                break;
            continue;
        }
        zeros = 0;
        if (!sum_is_right(&h)) {
            fprintf(stderr, "tar: This does not look like a tar archive\n");
            fprintf(stderr, "tar: Exiting with failure status due to previous errors\n");
            exit(2);
        }
        unsigned long long size = number_of(h.size, sizeof h.size);
        if (h.type == 'x' || h.type == 'g') {
            char *data = read_data(size);
            if (h.type == 'g') {
                free(data);
                continue;
            }
            /* Records "LENGTH KEY=VALUE\n". */
            for (char *p = data; p < data + size;) {
                char *end;
                unsigned long length = strtoul(p, &end, 10);
                if (!length || *end != ' ' || p + length > data + size)
                    break;
                char *key = end + 1, *equals = memchr(key, '=', (size_t)(p + length - key));
                if (equals) {
                    char *value = equals + 1;
                    size_t value_length = (size_t)(p + length - 1 - value);
                    if (strncmp(key, "path=", 5) == 0) {
                        free(long_name);
                        long_name = strndup(value, value_length);
                    } else if (strncmp(key, "linkpath=", 9) == 0) {
                        free(long_link);
                        long_link = strndup(value, value_length);
                    } else if (strncmp(key, "size=", 5) == 0) {
                        pax_size = strtoull(value, NULL, 10);
                        have_pax_size = 1;
                    } else if (strncmp(key, "mtime=", 6) == 0)
                        pax_mtime = strtoll(value, NULL, 10);
                }
                p += length;
            }
            free(data);
            continue;
        }
        if (h.type == 'L' || h.type == 'K') {
            char *data = read_data(size);
            if (h.type == 'L') {
                free(long_name);
                long_name = data;
            } else {
                free(long_link);
                long_link = data;
            }
            continue;
        }
        if (have_pax_size)
            size = pax_size;
        char name_buffer[257];
        if (h.prefix[0] && memcmp(h.magic, "ustar", 5) == 0 && h.magic[5] == 0)
            snprintf(name_buffer, sizeof name_buffer, "%.155s/%.100s", h.prefix, h.name);
        else
            snprintf(name_buffer, sizeof name_buffer, "%.100s", h.name);
        char link_buffer[101];
        snprintf(link_buffer, sizeof link_buffer, "%.100s", h.linkname);
        char *name = long_name ? long_name : name_buffer;
        const char *link = long_link ? long_link : link_buffer;
        long long mtime = pax_mtime >= 0 ? pax_mtime : (long long)number_of(h.mtime, sizeof h.mtime);
        unsigned long long mode = number_of(h.mode, sizeof h.mode);
        char type = h.type == 0 ? '0' : h.type;
        /* Files have no data. */
        unsigned long long data_size = (type == '0' || type == '7') ? size : (type == '1' || type == '2' || type == '5') ? 0 : size;

        while (*name == '/')
            name++;
        if (!is_wanted(name)) {
            skip_data(data_size);
        } else if (mode_letter == 't') {
            if (verbose)
                list_long(&h, name, link, size, mtime);
            else
                printf("%s\n", name);
            skip_data(data_size);
        } else {
            if (verbose && !to_stdout)
                printf("%s\n", name);
            else if (verbose)
                fprintf(stderr, "%s\n", name);
            if (unsafe(name)) {
                fprintf(stderr, "tar: %s: Member name contains '..'\n", name);
                status = 2;
                skip_data(data_size);
            } else if (type == '0' || type == '7') {
                extract_file(name, data_size, mode, mtime);
            } else if (type == '5') {
                if (!to_stdout) {
                    make_parents(name);
                    if (mkdir(name, 0700) != 0 && errno != EEXIST) {
                        fprintf(stderr, "tar: %s: Cannot mkdir: %s\n", name, strerror(errno));
                        status = 2;
                    } else {
                        laters = grow(laters, (later_count + 1) * sizeof *laters);
                        if (!(laters[later_count].name = strdup(name)))
                            no_memory();
                        laters[later_count].mtime = mtime;
                        laters[later_count].mode = mode;
                        later_count++;
                    }
                }
            } else if (type == '1') {
                if (!to_stdout)
                    extract_copy(name, link);
            } else {
                fprintf(stderr, "tar: %s: %s; not extracted\n", name,
                        type == '2' ? "a symbolic link (TheTaaJ has none)" : "not a file or a directory");
                status = 2;
                skip_data(data_size);
            }
        }
        free(long_name);
        free(long_link);
        long_name = long_link = NULL;
        have_pax_size = 0;
        pax_mtime = -1;
    }
    /* Directories: deepest last-made first, then their modes and times. */
    for (size_t i = later_count; i-- > 0;) {
        chmod(laters[i].name, (mode_t)(laters[i].mode & 07777));
        set_time(laters[i].name, laters[i].mtime);
        free(laters[i].name);
    }
    free(laters);
    for (int i = 0; i < wanted_count; i++)
        if (!found[i]) {
            fprintf(stderr, "tar: %s: Not found in archive\n", wanted[i]);
            status = 2;
        }
}

static void usage(void)
{
    fprintf(stderr, "usage: tar -c [-v] [-C DIR] -f ARCHIVE NAME...\n"
                    "       tar -x [-vO] [-C DIR] -f ARCHIVE [NAME...]\n"
                    "       tar -t [-v] -f ARCHIVE [NAME...]\n");
    exit(2);
}

/* The words, the first one's letters made options. */
static char **words;

int main(int argc, char **argv)
{
    /* "tar cvf ARCHIVE ...": the first word's letters, as options. */
    words = argv;
    int count = argc;
    if (argc > 1 && argv[1][0] != '-') {
        size_t letters = strlen(argv[1]);
        words = grow(NULL, (size_t)(argc + 1 + (int)letters) * sizeof *words);
        count = 0;
        words[count++] = argv[0];
        int next = 2;
        for (size_t i = 0; i < letters; i++) {
            char *option = grow(NULL, 3);
            option[0] = '-';
            option[1] = argv[1][i];
            option[2] = 0;
            words[count++] = option;
            if ((argv[1][i] == 'f' || argv[1][i] == 'C') && next < argc)
                words[count++] = argv[next++];
        }
        for (int i = next; i < argc; i++)
            words[count++] = argv[i];
        words[count] = NULL;
    }
    int option;
    while ((option = getopt(count, words, "ctxvOf:C:")) != -1) {
        switch (option) {
        case 'c': case 't': case 'x':
            if (mode_letter && mode_letter != option) {
                fprintf(stderr, "tar: You may not specify more than one '-Acdtrux', '--delete' or  '--test-label' option\n");
                exit(2);
            }
            mode_letter = (char)option;
            break;
        case 'v': verbose = 1; break;
        case 'O': to_stdout = 1; break;
        case 'f': archive_name = optarg; break;
        case 'C': directory = optarg; break;
        default: usage();
        }
    }
    if (!mode_letter) {
        fprintf(stderr, "tar: You must specify one of the '-Acdtrux', '--delete' or '--test-label' options\n");
        exit(2);
    }
    if (!archive_name)
        archive_name = "-";
    int stdio = strcmp(archive_name, "-") == 0;
    if (mode_letter == 'c')
        archive = stdio ? stdout : fopen(archive_name, "wb");
    else
        archive = stdio ? stdin : fopen(archive_name, "rb");
    if (!archive) {
        fprintf(stderr, "tar: %s: Cannot open: %s\n", archive_name, strerror(errno));
        fprintf(stderr, "tar: Error is not recoverable: exiting now\n");
        exit(2);
    }
    /* -v's names go to standard error when the archive is on standard
     * output, as GNU's. */
    if (mode_letter == 'c' && stdio && verbose) {
        int fd = dup(1);
        if (fd < 0 || dup2(2, 1) < 0 || !(archive = fdopen(fd, "wb"))) {
            perror("tar");
            exit(2);
        }
    }
    if (directory && chdir(directory) != 0) {
        fprintf(stderr, "tar: %s: Cannot open: %s\n", directory, strerror(errno));
        exit(2);
    }
    if (mode_letter == 'c')
        create(words + optind, count - optind);
    else {
        wanted = words + optind;
        wanted_count = count - optind;
        found = calloc((size_t)wanted_count + 1, 1);
        if (!found)
            no_memory();
        read_archive();
    }
    if (fflush(archive) != 0 || (archive != stdout && archive != stdin && fclose(archive) != 0)) {
        fprintf(stderr, "tar: %s: cannot write: %s\n", archive_name, strerror(errno));
        status = 2;
    }
    if (status)
        fprintf(stderr, "tar: Exiting with failure status due to previous errors\n");
    return status;
}
