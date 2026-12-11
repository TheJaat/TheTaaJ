/* sys/quota.h - an owner's disk quota (fstools-1): Linux's quotactl, its
 * Q_GETQUOTA and Q_SETQUOTA for user quotas, on the file service's
 * QUOTA_GET and QUOTA_SET (libc/src/quota.rs). `special` is any path on
 * the volume. Block limits in units of 1 KiB, use in bytes, as Linux. */

#ifndef _SYS_QUOTA_H
#define _SYS_QUOTA_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define USRQUOTA 0
#define GRPQUOTA 1
#define QCMD(cmd, type) (((cmd) << 8) | ((type) & 0xff))
#define Q_GETQUOTA 0x800007
#define Q_SETQUOTA 0x800008

#define QIF_BLIMITS 1
#define QIF_SPACE 2
#define QIF_ILIMITS 4
#define QIF_INODES 8
#define QIF_ALL 0x3f

struct dqblk {
    uint64_t dqb_bhardlimit;
    uint64_t dqb_bsoftlimit;
    uint64_t dqb_curspace;
    uint64_t dqb_ihardlimit;
    uint64_t dqb_isoftlimit;
    uint64_t dqb_curinodes;
    uint64_t dqb_btime;
    uint64_t dqb_itime;
    uint32_t dqb_valid;
};

int quotactl(int cmd, const char *special, int id, char *addr);

#ifdef __cplusplus
}
#endif

#endif
