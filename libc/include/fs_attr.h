/* fs_attr.h - a file's attributes with their types (J111), after
 * Haiku's: what sys/xattr.h cannot say. An attribute is a small named
 * value kept with a file - a mail's sender, a song's rating - and on
 * TaajFS it has a type; an index (fs_index.h) holds the attributes of
 * one name and type, and a query (fs_query.h) finds files by them.
 *
 *   int32_t rating = 4;
 *   fs_write_attr(fd, "rating", B_INT32_TYPE, 0, &rating, sizeof rating);
 *
 * A value is kept whole, at most 8192 bytes (XATTR_SIZE_MAX: what a
 * request carries; TaajFS keeps up to 64 KiB, which its own tools
 * write), and the names of a file's attributes fit in 4 KiB together.
 * An int32 is 4 bytes, an int64 or a time or a double 8, a bool 1; a
 * string or raw any number. A directory has them as a file does (TaajFS
 * version 23). Errors are -1 with errno, as the rest of the C library,
 * not Haiku's status codes. */

#ifndef _FS_ATTR_H
#define _FS_ATTR_H

#include <dirent.h>
#include <stdint.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The types: Haiku's codes, four letters each. */
#define __TAAJ_TYPE(a, b, c, d) (((uint32_t)(a) << 24) | ((uint32_t)(b) << 16) | ((uint32_t)(c) << 8) | (uint32_t)(d))
#define B_STRING_TYPE __TAAJ_TYPE('C', 'S', 'T', 'R')
#define B_INT32_TYPE  __TAAJ_TYPE('L', 'O', 'N', 'G')
#define B_INT64_TYPE  __TAAJ_TYPE('L', 'L', 'N', 'G')
#define B_DOUBLE_TYPE __TAAJ_TYPE('D', 'B', 'L', 'E')
#define B_BOOL_TYPE   __TAAJ_TYPE('B', 'O', 'O', 'L')
#define B_TIME_TYPE   __TAAJ_TYPE('T', 'I', 'M', 'E')
#define B_RAW_TYPE    __TAAJ_TYPE('R', 'A', 'W', 'T')

struct attr_info {
    uint32_t type;
    off_t size;
};

/* Up to `length` bytes of the value from `pos`: how many (0 past its
 * end). `type` is not looked at, as on Haiku. */
ssize_t fs_read_attr(int fd, const char *attribute, uint32_t type, off_t pos, void *buffer, size_t length);
/* The attribute is `type`, with `length` bytes at `pos` (the bytes
 * before `pos` kept if it was of that type). How many were written;
 * EINVAL if the value cannot be of `type`, E2BIG past 8192 bytes, ENOSPC
 * if the file's attributes are full, ENOTSUP where none are kept. */
ssize_t fs_write_attr(int fd, const char *attribute, uint32_t type, off_t pos, const void *buffer, size_t length);
/* ENOENT if there is none of that name. */
int fs_remove_attr(int fd, const char *attribute);
int fs_stat_attr(int fd, const char *attribute, struct attr_info *info);

/* The names of a file's attributes, as readdir reads a directory's. */
DIR *fs_open_attr_dir(const char *path);
DIR *fs_fopen_attr_dir(int fd);
struct dirent *fs_read_attr_dir(DIR *dir);
void fs_rewind_attr_dir(DIR *dir);
int fs_close_attr_dir(DIR *dir);

#ifdef __cplusplus
}
#endif

#endif
