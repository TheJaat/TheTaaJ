/* cquota - a disk quota through the C library (fstools-1): quotactl's
   Q_SETQUOTA and Q_GETQUOTA for owner 0 on "/", and a write past the
   limit failing with EDQUOT; the limit taken away again at the end.
   Then truncate on a full disk (batch1-watch-fix): the disk filled, a
   file cut short keeps its first bytes, a growth that does not fit is
   ENOSPC with the file as it was. Built for fstools64-test alone. */

#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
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

    /* truncate on a full disk. */
    static char data[40000], back[40000];
    for (int i = 0; i < (int)sizeof data; i++)
        data[i] = (char)(i * 7 + i / 251);
    fd = open("keep", O_CREAT | O_WRONLY | O_TRUNC, 0644);
    CHECK(fd >= 0 && write(fd, data, sizeof data) == (ssize_t)sizeof data && close(fd) == 0, "keep written");
    /* Not zeros: a disk that kept zeros as holes would never fill. */
    static char piece[65536];
    memset(piece, 9, sizeof piece);
    fd = open("filler", O_CREAT | O_WRONLY | O_TRUNC, 0644);
    long filled = 0;
    ssize_t n;
    errno = 0;
    while (fd >= 0 && (n = write(fd, piece, sizeof piece)) > 0)
        filled += (long)n;
    int full = errno == ENOSPC;
    if (fd >= 0)
        close(fd);
    CHECK(full, "the disk filled: ENOSPC");
    CHECK(truncate("keep", 10000) == 0, "keep cut short on a full disk");
    fd = open("keep", O_RDONLY);
    ssize_t got = fd >= 0 ? read(fd, back, sizeof back) : -1;
    if (fd >= 0)
        close(fd);
    CHECK(got == 10000 && memcmp(back, data, 10000) == 0, "cut short: its first 10000 bytes kept");
    /* Full again (the cut gave room back), then a growth. */
    fd = open("filler", O_WRONLY | O_APPEND);
    while (fd >= 0 && write(fd, piece, 4096) > 0)
        ;
    if (fd >= 0)
        close(fd);
    errno = 0;
    int grew = truncate("keep", 8 << 20);
    int grow_errno = errno;
    fd = open("keep", O_RDONLY);
    got = fd >= 0 ? read(fd, back, sizeof back) : -1;
    off_t size = fd >= 0 ? lseek(fd, 0, SEEK_END) : -1;
    if (fd >= 0)
        close(fd);
    if (grew == 0) {
        CHECK(size == 8 << 20 && got >= 10000 && memcmp(back, data, 10000) == 0, "grown (holes): its bytes kept");
        printf("cquota: truncate on a full disk: cut short kept, grown with holes\n");
    } else {
        CHECK(grow_errno == ENOSPC && size == 10000 && got == 10000 && memcmp(back, data, 10000) == 0,
              "a growth that does not fit: ENOSPC, as it was");
        printf("cquota: truncate on a full disk: cut short kept, a growth refused (%s), as it was\n", strerror(grow_errno));
    }
    CHECK(unlink("filler") == 0 && unlink("keep") == 0, "the filler and keep removed");
    printf("cquota: the disk was filled with %ld KiB\n", filled / 1024);

    printf("cquota: %d checks, %s\n", checks, failed ? "some failed" : "all passed");
    return failed != 0;
}
