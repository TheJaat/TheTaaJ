/* sys/statvfs.h - how big a file system is and how much room is left
 * (K227): the file service's SPACE, in libc/src/statvfs.rs. ENOSYS
 * where the service cannot say (/tmp's files in memory, /proc, /dev). */

#ifndef _SYS_STATVFS_H
#define _SYS_STATVFS_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Counts of blocks and of files: 64 bits on every machine (unsigned
 * long long on i686, K175), as the file protocol's SPACE says them and
 * as blkcnt_t is - a volume of more than 2^32 blocks fits. */
#ifndef __TAAJ_FSBLKCNT_T /* sys/types.h has them too */
#define __TAAJ_FSBLKCNT_T
#if __SIZEOF_LONG__ == 4
typedef unsigned long long fsblkcnt_t;
typedef unsigned long long fsfilcnt_t;
#else
typedef unsigned long fsblkcnt_t;
typedef unsigned long fsfilcnt_t;
#endif
#endif

struct statvfs {
    unsigned long f_bsize;
    unsigned long f_frsize;
    fsblkcnt_t f_blocks;
    fsblkcnt_t f_bfree;
    fsblkcnt_t f_bavail;
    fsfilcnt_t f_files;
    fsfilcnt_t f_ffree;
    fsfilcnt_t f_favail;
    unsigned long f_fsid;
    unsigned long f_flag;
    unsigned long f_namemax;
};

#define ST_RDONLY 1
#define ST_NOSUID 2

int statvfs(const char *path, struct statvfs *out);
int fstatvfs(int fd, struct statvfs *out);

#ifdef __cplusplus
}
#endif

#endif
