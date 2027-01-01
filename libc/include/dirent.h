/* dirent.h - the names in a directory.
 *
 *   DIR *dir = opendir("docs");
 *   for (struct dirent *e; (e = readdir(dir)) != NULL;)
 *       puts(e->d_name);
 *   closedir(dir);
 *
 * "." and ".." come first, then the directory's own names, which are
 * read all at once by opendir: a name made or removed after that is not
 * seen until the directory is opened again. */

#ifndef _DIRENT_H
#define _DIRENT_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

struct dirent {
    ino_t d_ino;          /* the number stat gives it (st_ino) */
    off_t d_off;
    unsigned short d_reclen;
    unsigned char d_type; /* DT_REG, DT_DIR or DT_LNK */
    char d_name[256];
};

/* d_type, with Linux's numbers. TheTaaJ's files are directories, files
 * and symbolic links; the others are for programs that name them. */
#define DT_UNKNOWN 0
#define DT_FIFO 1
#define DT_CHR 2
#define DT_DIR 4
#define DT_BLK 6
#define DT_REG 8
#define DT_LNK 10
#define DT_SOCK 12

typedef struct __taaj_dir DIR;

DIR *opendir(const char *path);
struct dirent *readdir(DIR *dir);
void rewinddir(DIR *dir);
int closedir(DIR *dir);
/* opendir on a descriptor opened with O_DIRECTORY; closedir closes it. */
DIR *fdopendir(int fd);
/* A descriptor for the directory dir reads (opened when first asked
 * for, closed by closedir). */
int dirfd(DIR *dir);

/* readdir_r (POSIX, obsolescent): the next entry copied into `entry`,
 * *result pointing at it - or NULL at the end; 0, or an error number.
 * (libc/c/posix.c) */
int readdir_r(DIR *__restrict dir, struct dirent *__restrict entry, struct dirent **__restrict result);
/* telldir and seekdir (XSI): where readdir has got to, and going back
 * (or on) to such a place. The names are those read when the directory
 * was opened, so a place stays good until closedir. */
long telldir(DIR *dir);
void seekdir(DIR *dir, long place);

/* scandir(path, &list, keep, order): every entry of the directory that
 * keep (if not null) says yes to, each copied into memory of its own,
 * in a list made with malloc, sorted by order (if not null; alphasort:
 * by name, strcmp's order - the C locale's, the only one). How many, or
 * -1 with errno; the caller frees each entry, then the list. */
int scandir(const char *path, struct dirent ***list, int (*keep)(const struct dirent *),
            int (*order)(const struct dirent **, const struct dirent **));
int alphasort(const struct dirent **a, const struct dirent **b);

#ifdef __cplusplus
}
#endif

#endif
