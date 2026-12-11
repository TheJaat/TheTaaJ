/* fs_query.h - files found by their attributes (J112, J113), after
 * Haiku's: a query of a directory, answered from the volume's indexes
 * (fs_index.h), and one that stays open and says what changes.
 *
 *   DIR *q = fs_open_query("/mail", "rating > 3 && from == \"a*\"", 0);
 *   for (struct dirent *e; (e = fs_read_query(q)) != NULL;)
 *       puts(e->d_name);            -- "inbox/1", from /mail
 *   fs_close_query(q);
 *
 * The language: ==, !=, <, <=, >, >= of an attribute and a value
 * ("text", with * and ? in it for == and !=; a number; true or false);
 * && before ||; !; brackets. name, size and modified are each file's
 * own. A query must have a term an index answers (ENOTSUP if not);
 * EINVAL if it is not a query.
 *
 * Haiku asks a whole volume, by device number; TheTaaJ asks a directory
 * (only what is under it is found), and a name is the path of a match
 * from there - d_name holds 255 bytes of it, get_path_for_dirent the
 * whole path from the root. readdir reads a query as fs_read_query.
 *
 * Live (B_LIVE_QUERY): fs_read_query reads the matches of when it was
 * opened; then fs_read_query_update says each change, where Haiku sends
 * messages to a port. */

#ifndef _FS_QUERY_H
#define _FS_QUERY_H

#include <dirent.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define B_LIVE_QUERY 0x00000001

/* A live query's changes: a file now matches, or no longer does (Haiku's
 * opcodes); changes were lost and it should be asked again; it cannot be
 * answered any more (its index or directory went). */
#define B_ENTRY_CREATED    1
#define B_ENTRY_REMOVED    2
#define B_QUERY_OVERFLOWED 100
#define B_QUERY_ENDED      101

struct query_update {
    int32_t opcode;
    char path[4096]; /* from the directory asked; empty for the last two */
};

DIR *fs_open_query(const char *directory, const char *query, uint32_t flags);
struct dirent *fs_read_query(DIR *query);
int fs_close_query(DIR *query);
/* `entry` must be the last fs_read_query gave. ERANGE if it does not
 * fit in `length`. */
int get_path_for_dirent(struct dirent *entry, char *buffer, size_t length);
/* 1 if a change came, 0 if none within `timeout` ms (-1: wait), -1
 * with errno; EINVAL if the query is not live. */
int fs_read_query_update(DIR *query, struct query_update *update, int timeout);

#ifdef __cplusplus
}
#endif

#endif
