/* cquota - a disk quota through the C library (fstools-1): quotactl's
   Q_SETQUOTA and Q_GETQUOTA for owner 0 on "/", and a write past the
   limit failing with EDQUOT; the limit taken away again at the end.
   Built for fstools64-test alone. */

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/quota.h>
#include <unistd.h>

static int checks, failed;

#define CHECK(ok, what)                                                  \
    do {                                                                 \
        checks++;                                                        \
        if (!(ok)) {                                                     \
            failed++;                                                    \
            printf("cquota: FAILED: %s (errno %d)\n", what, errno);      \
        }                                                                \
    } while (0)

int main(void)
{
    struct dqblk quota;
    memset(&quota, 0, sizeof quota);

    /* Turned on: a limit far above what is used, so the volume counts. */
    quota.dqb_bhardlimit = 1u << 30;
    CHECK(quotactl(QCMD(Q_SETQUOTA, USRQUOTA), "/", 0, (char *)&quota) == 0, "a limit set");
    memset(&quota, 0, sizeof quota);
    CHECK(quotactl(QCMD(Q_GETQUOTA, USRQUOTA), "/", 0, (char *)&quota) == 0, "the quota read");
    CHECK(quota.dqb_bhardlimit == 1u << 30 && quota.dqb_ihardlimit == 0, "the limits as set");
    CHECK(quota.dqb_curspace > 0 && quota.dqb_curspace % 1024 == 0 && quota.dqb_curinodes > 0, "the use, in bytes and files");
    CHECK((quota.dqb_valid & (QIF_BLIMITS | QIF_SPACE)) == (QIF_BLIMITS | QIF_SPACE), "what is said, said valid");
    printf("cquota: owner 0 uses %llu KiB in %llu files\n", (unsigned long long)(quota.dqb_curspace / 1024),
           (unsigned long long)quota.dqb_curinodes);

    /* The limit at what is used: one more file is past it. */
    quota.dqb_bhardlimit = quota.dqb_curspace / 1024;
    CHECK(quotactl(QCMD(Q_SETQUOTA, USRQUOTA), "/", 0, (char *)&quota) == 0, "the limit at the use");
    errno = 0;
    int fd = open("over-quota", O_CREAT | O_WRONLY | O_TRUNC, 0644);
    ssize_t written = fd >= 0 ? write(fd, "past the limit\n", 15) : -1;
    if (fd >= 0)
        close(fd);
    CHECK((fd < 0 || written < 0) && errno == EDQUOT, "a write past the limit: EDQUOT");
    printf("cquota: a write past the limit: %s\n", strerror(errno));

    /* Wrong requests. */
    errno = 0;
    CHECK(quotactl(QCMD(Q_GETQUOTA, GRPQUOTA), "/", 0, (char *)&quota) == -1 && errno == EINVAL, "group quotas: EINVAL");
    errno = 0;
    CHECK(quotactl(QCMD(Q_GETQUOTA, USRQUOTA), "/", 0, NULL) == -1 && errno == EFAULT, "no dqblk: EFAULT");
    errno = 0;
    CHECK(quotactl(QCMD(Q_GETQUOTA, USRQUOTA), "/tmp", 0, (char *)&quota) == -1 && errno == ESRCH,
          "/tmp keeps none: ESRCH");

    /* Taken away. */
    memset(&quota, 0, sizeof quota);
    CHECK(quotactl(QCMD(Q_SETQUOTA, USRQUOTA), "/", 0, (char *)&quota) == 0, "no limit again");
    fd = open("over-quota", O_CREAT | O_WRONLY | O_TRUNC, 0644);
    CHECK(fd >= 0 && write(fd, "fits now\n", 9) == 9 && close(fd) == 0, "the same write, no limit");

    printf("cquota: %d checks, %s\n", checks, failed ? "some failed" : "all passed");
    return failed != 0;
}
