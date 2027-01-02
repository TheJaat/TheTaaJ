/* aio.c - asynchronous input and output, each request carried out
 * before the call that asks for it returns (aio.h says why that is
 * POSIX's, and what each call does). */

#include <aio.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

/* signal.c: `signal` queued to this program with `value` and si_code
 * `code`; 0 or an errno. */
int __taaj_signal_notify(int signal, union sigval value, int code);

struct call {
    void (*function)(union sigval);
    union sigval value;
};

static void *call_thread(void *argument)
{
    struct call call = *(struct call *)argument;
    free(argument);
    call.function(call.value);
    return NULL;
}

/* What `event` says to do once a request is done. A notification that
 * cannot be given (no memory for a thread, the signal queue full) is
 * lost, as on any system: the request itself is done. */
static void notify(const struct sigevent *event)
{
    if (event == NULL)
        return;
    if (event->sigev_notify == SIGEV_SIGNAL) {
        (void)__taaj_signal_notify(event->sigev_signo, event->sigev_value, SI_ASYNCIO);
    } else if (event->sigev_notify == SIGEV_THREAD && event->sigev_notify_function != NULL) {
        struct call *call = malloc(sizeof *call);
        if (call == NULL)
            return;
        call->function = event->sigev_notify_function;
        call->value = event->sigev_value;
        pthread_attr_t own, *attributes = event->sigev_notify_attributes;
        if (attributes == NULL) {
            pthread_attr_init(&own);
            attributes = &own;
        }
        pthread_t thread;
        int detach = 0;
        pthread_attr_getdetachstate(attributes, &detach);
        if (pthread_create(&thread, attributes, call_thread, call) != 0) {
            free(call);
        } else if (detach != PTHREAD_CREATE_DETACHED) {
            pthread_detach(thread);
        }
        if (attributes == &own)
            pthread_attr_destroy(&own);
    }
}

/* The checks every request gets: 0, or -1 with errno. */
static int check(const struct aiocb *request, int offset_used)
{
    if (request == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (fcntl(request->aio_fildes, F_GETFL) < 0) {
        errno = EBADF;
        return -1;
    }
    if (request->aio_reqprio < 0 || (offset_used && request->aio_offset < 0)) {
        errno = EINVAL;
        return -1;
    }
    const struct sigevent *event = &request->aio_sigevent;
    if (event->sigev_notify != SIGEV_NONE && event->sigev_notify != SIGEV_SIGNAL &&
        event->sigev_notify != SIGEV_THREAD) {
        errno = EINVAL;
        return -1;
    }
    if (event->sigev_notify == SIGEV_SIGNAL && (event->sigev_signo <= 0 || event->sigev_signo >= NSIG)) {
        errno = EINVAL;
        return -1;
    }
    return 0;
}

/* The request's end kept for aio_error and aio_return. */
static void done(struct aiocb *request, ssize_t result)
{
    request->__result = result;
    request->__error = result < 0 ? errno : 0;
}

static void do_read(struct aiocb *request)
{
    void *buffer = (void *)request->aio_buf;
    ssize_t n = pread(request->aio_fildes, buffer, request->aio_nbytes, request->aio_offset);
    if (n < 0 && errno == ESPIPE)
        n = read(request->aio_fildes, buffer, request->aio_nbytes);
    done(request, n);
}

static void do_write(struct aiocb *request)
{
    const void *buffer = (const void *)request->aio_buf;
    int flags = fcntl(request->aio_fildes, F_GETFL);
    ssize_t n;
    if (flags >= 0 && (flags & O_APPEND)) {
        n = write(request->aio_fildes, buffer, request->aio_nbytes);
    } else {
        n = pwrite(request->aio_fildes, buffer, request->aio_nbytes, request->aio_offset);
        if (n < 0 && errno == ESPIPE)
            n = write(request->aio_fildes, buffer, request->aio_nbytes);
    }
    done(request, n);
}

int aio_read(struct aiocb *request)
{
    if (check(request, 1) != 0)
        return -1;
    int saved = errno;
    do_read(request);
    notify(&request->aio_sigevent);
    errno = saved;
    return 0;
}

int aio_write(struct aiocb *request)
{
    if (check(request, 1) != 0)
        return -1;
    int saved = errno;
    do_write(request);
    notify(&request->aio_sigevent);
    errno = saved;
    return 0;
}

int aio_fsync(int operation, struct aiocb *request)
{
    if (operation != O_SYNC && operation != O_DSYNC) {
        errno = EINVAL;
        return -1;
    }
    if (check(request, 0) != 0)
        return -1;
    int saved = errno;
    done(request, operation == O_SYNC ? fsync(request->aio_fildes) : fdatasync(request->aio_fildes));
    notify(&request->aio_sigevent);
    errno = saved;
    return 0;
}

int aio_error(const struct aiocb *request)
{
    return request->__error;
}

ssize_t aio_return(struct aiocb *request)
{
    return request->__result;
}

int aio_cancel(int fd, struct aiocb *request)
{
    if (fcntl(fd, F_GETFL) < 0) {
        errno = EBADF;
        return -1;
    }
    if (request != NULL && request->aio_fildes != fd) {
        errno = EINVAL;
        return -1;
    }
    /* Every request was done as it was asked for. */
    return AIO_ALLDONE;
}

int aio_suspend(const struct aiocb *const list[], int count, const struct timespec *timeout)
{
    if (count < 0) {
        errno = EINVAL;
        return -1;
    }
    for (int i = 0; i < count; i++)
        if (list[i] != NULL)
            return 0; /* done already */
    /* None listed: none will ever end, so only the time, or a signal,
     * ends the wait. */
    if (timeout != NULL) {
        if (nanosleep(timeout, NULL) != 0)
            return -1; /* EINTR: a signal came; EINVAL: a bad time */
        errno = EAGAIN;
        return -1;
    }
    pause(); /* returns only when a signal's handler has run: EINTR */
    return -1;
}

int lio_listio(int mode, struct aiocb *__restrict const list[], int count, struct sigevent *notification)
{
    if ((mode != LIO_WAIT && mode != LIO_NOWAIT) || count < 0) {
        errno = EINVAL;
        return -1;
    }
    if (mode == LIO_NOWAIT && notification != NULL) {
        int how = notification->sigev_notify;
        if ((how != SIGEV_NONE && how != SIGEV_SIGNAL && how != SIGEV_THREAD) ||
            (how == SIGEV_SIGNAL && (notification->sigev_signo <= 0 || notification->sigev_signo >= NSIG))) {
            errno = EINVAL;
            return -1;
        }
    }
    int saved = errno, failed = 0;
    for (int i = 0; i < count; i++) {
        struct aiocb *request = list[i];
        if (request == NULL || request->aio_lio_opcode == LIO_NOP)
            continue;
        if (request->aio_lio_opcode != LIO_READ && request->aio_lio_opcode != LIO_WRITE) {
            request->__error = EINVAL;
            request->__result = -1;
            failed = 1;
            continue;
        }
        if (check(request, 1) != 0) {
            request->__error = errno;
            request->__result = -1;
            failed = 1;
            continue;
        }
        if (request->aio_lio_opcode == LIO_READ)
            do_read(request);
        else
            do_write(request);
        if (request->__error != 0)
            failed = 1;
        notify(&request->aio_sigevent);
    }
    if (mode == LIO_NOWAIT)
        notify(notification);
    /* LIO_WAIT: EIO if any request failed (POSIX). LIO_NOWAIT: every
     * request was taken, so 0 - its failures are aio_error's to say,
     * as musl does; -1 would read as "nothing was queued". */
    if (failed && mode == LIO_WAIT) {
        errno = EIO;
        return -1;
    }
    errno = saved;
    return 0;
}
