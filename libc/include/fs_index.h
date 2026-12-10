/* fs_index.h - the indexes of a volume (J112), after Haiku's: for one
 * attribute name and type, every file on the volume that has it, in
 * order of its value. A query (fs_query.h) is answered from them, never
 * by reading every file.
 *
 *   fs_create_index("/", "rating", B_INT32_TYPE, 0);
 *
 * Haiku names a volume by its device number; TheTaaJ by any path on it.
 * The types are fs_attr.h's; a raw attribute cannot be indexed (EINVAL),
 * and neither can name, size or modified, which a query has anyway.
 * Only TaajFS keeps indexes: elsewhere ENOTSUP. */

#ifndef _FS_INDEX_H
#define _FS_INDEX_H

#include <dirent.h>
#include <stdint.h>
#include <fs_attr.h>

#ifdef __cplusplus
extern "C" {
#endif

struct index_info {
    uint32_t type;
};

/* `flags` must be 0. EEXIST if it is indexed already. */
int fs_create_index(const char *path, const char *name, uint32_t type, uint32_t flags);
/* ENOENT if there is no index of that name. */
int fs_remove_index(const char *path, const char *name);
int fs_stat_index(const char *path, const char *name, struct index_info *info);

/* The names of the volume's indexes, as readdir reads a directory's. */
DIR *fs_open_index_dir(const char *path);
struct dirent *fs_read_index_dir(DIR *dir);
void fs_rewind_index_dir(DIR *dir);
int fs_close_index_dir(DIR *dir);

#ifdef __cplusplus
}
#endif

#endif
