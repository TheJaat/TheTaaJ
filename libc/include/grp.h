/* grp.h - the groups of the system, as Unix keeps them in /etc/group.
 *
 * TheTaaJ has no users, and so no groups (pwd.h says why): no group is
 * ever found. getgrnam and getgrgid return NULL, and their _r forms
 * return 0 with *result set to NULL - POSIX's "no such group". */

#ifndef _GRP_H
#define _GRP_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

struct group {
    char *gr_name;
    char *gr_passwd;
    gid_t gr_gid;
    char **gr_mem;
};

struct group *getgrnam(const char *name);
struct group *getgrgid(gid_t gid);
int getgrnam_r(const char *name, struct group *entry, char *buffer, size_t size, struct group **result);
int getgrgid_r(gid_t gid, struct group *entry, char *buffer, size_t size, struct group **result);

#ifdef __cplusplus
}
#endif

#endif
