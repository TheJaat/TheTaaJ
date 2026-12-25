/* sys/xattr.h - a file's extended attributes (J111): small named values
 * kept with it. On TaajFS they are typed (string, int32, ...); these
 * calls read and write their bytes, and a new one is of type raw. A
 * name is 1 to 255 bytes; a value up to XATTR_SIZE_MAX, what one request
 * to the file service carries (TaajFS keeps up to 64 KiB, version 24,
 * which its own tools write); the names of a file's attributes together
 * fit in 4 KiB.
 * A directory has them as a file does (TaajFS version 23); /tmp keeps
 * them in memory; FAT, /dev and /proc
 * keep none (ENOTSUP). The l- forms act on a symbolic link itself, which
 * has none here (ENODATA, and EPERM to set one, as Linux says). */

#ifndef _SYS_XATTR_H
#define _SYS_XATTR_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

/* setxattr's flags: only if there is no such attribute yet (else
 * EEXIST), or only if there is (else ENODATA). */
#define XATTR_CREATE  1
#define XATTR_REPLACE 2

#define XATTR_NAME_MAX 255
#define XATTR_SIZE_MAX 8192
#define XATTR_LIST_MAX 4096

ssize_t getxattr(const char *path, const char *name, void *value, size_t size);
ssize_t lgetxattr(const char *path, const char *name, void *value, size_t size);
ssize_t fgetxattr(int fd, const char *name, void *value, size_t size);
int setxattr(const char *path, const char *name, const void *value, size_t size, int flags);
int lsetxattr(const char *path, const char *name, const void *value, size_t size, int flags);
int fsetxattr(int fd, const char *name, const void *value, size_t size, int flags);
ssize_t listxattr(const char *path, char *list, size_t size);
ssize_t llistxattr(const char *path, char *list, size_t size);
ssize_t flistxattr(int fd, char *list, size_t size);
int removexattr(const char *path, const char *name);
int lremovexattr(const char *path, const char *name);
int fremovexattr(int fd, const char *name);

#ifdef __cplusplus
}
#endif

#endif
