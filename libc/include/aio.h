/* aio.h - asynchronous input and output (POSIX): a read, write or
 * fsync asked for with a control block (struct aiocb), its end learned
 * later (libc/c/aio.c).
 *
 * TheTaaJ carries each request out before aio_read, aio_write,
 * aio_fsync or lio_listio returns - POSIX lets a request complete at
 * once - so the program does not run meanwhile, and the file is not
 * read or written in the background. What follows is as POSIX says:
 * aio_error gives 0 or the request's errno (never EINPROGRESS: it is
 * done), aio_return its count or -1, aio_suspend returns at once when
 * any request is listed, aio_cancel finds nothing left to cancel
 * (AIO_ALLDONE). The notification is given after the request is done:
 * SIGEV_SIGNAL queues the signal with its value (si_code SI_ASYNCIO),
 * SIGEV_THREAD calls the function on a thread of its own (made with
 * sigev_notify_attributes), SIGEV_NONE nothing. A read or write at an
 * offset is pread's or pwrite's; on a descriptor that has no offsets (a
 * pipe, a socket) read's or write's, and a write to a file open with
 * O_APPEND goes at its end, as write's. aio_reqprio is checked (not
 * below 0) and otherwise unused: every request runs at once. */
#ifndef _AIO_H
#define _AIO_H

#include <signal.h>
#include <sys/types.h>
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

struct aiocb {
    int aio_fildes;
    int aio_lio_opcode;           /* lio_listio's: LIO_READ, LIO_WRITE, LIO_NOP */
    int aio_reqprio;
    volatile void *aio_buf;
    size_t aio_nbytes;
    struct sigevent aio_sigevent;
    off_t aio_offset;
    /* The request's end, for aio_error and aio_return. */
    int __error;
    ssize_t __result;
    char __rest[32];
};

#define AIO_CANCELED 0
#define AIO_NOTCANCELED 1
#define AIO_ALLDONE 2

#define LIO_READ 0
#define LIO_WRITE 1
#define LIO_NOP 2

#define LIO_WAIT 0
#define LIO_NOWAIT 1

int aio_read(struct aiocb *request);
int aio_write(struct aiocb *request);
int aio_fsync(int operation, struct aiocb *request);
int aio_error(const struct aiocb *request);
ssize_t aio_return(struct aiocb *request);
int aio_cancel(int fd, struct aiocb *request);
int aio_suspend(const struct aiocb *const list[], int count, const struct timespec *timeout);
int lio_listio(int mode, struct aiocb *__restrict const list[], int count, struct sigevent *notification);

#ifdef __cplusplus
}
#endif

#endif
