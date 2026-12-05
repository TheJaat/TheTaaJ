/* sys/uio.h - reading into and writing from several buffers at once. */
#ifndef _SYS_UIO_H
#define _SYS_UIO_H

#include <sys/types.h>

struct iovec {
    void *iov_base; /* where */
    size_t iov_len; /* how many bytes */
};

/* The most buffers in one call. */
#define IOV_MAX 1024

/* readv(fd, buffers, count): read as read() would into one buffer as
 * long as all of them, filling each in turn; writev the same, writing.
 * What a short read or write leaves is left: the count says how much. */
ssize_t readv(int fd, const struct iovec *buffers, int count);
ssize_t writev(int fd, const struct iovec *buffers, int count);

#endif
