/* threads.c - C11's threads (threads.h) on POSIX's (pthread.h, the Rust
 * half's threads.rs): each a few lines turning one's names, types and
 * answers into the other's (J86). */

#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <threads.h>

/* ---- threads ---- */

/* A C11 thread's function returns an int, a pthread's a pointer: the
 * thread starts here, which calls one and returns the other. */
struct start {
    thrd_start_t function;
    void *argument;
};

static void *start_thread(void *given)
{
    struct start start = *(struct start *)given;
    free(given);
    return (void *)(intptr_t)start.function(start.argument);
}

int thrd_create(thrd_t *thread, thrd_start_t function, void *argument)
{
    struct start *start = malloc(sizeof *start);
    if (start == NULL)
        return thrd_nomem;
    start->function = function;
    start->argument = argument;
    int error = pthread_create(thread, NULL, start_thread, start);
    if (error != 0) {
        free(start);
        return error == EAGAIN || error == ENOMEM ? thrd_nomem : thrd_error;
    }
    return thrd_success;
}

thrd_t thrd_current(void)
{
    return pthread_self();
}

int thrd_equal(thrd_t a, thrd_t b)
{
    return pthread_equal(a, b);
}

int thrd_detach(thrd_t thread)
{
    return pthread_detach(thread) == 0 ? thrd_success : thrd_error;
}

int thrd_join(thrd_t thread, int *result)
{
    void *value;
    if (pthread_join(thread, &value) != 0)
        return thrd_error;
    if (result != NULL)
        *result = (int)(intptr_t)value;
    return thrd_success;
}

void thrd_exit(int result)
{
    pthread_exit((void *)(intptr_t)result);
}

/* 0 when the whole time has passed; -1 if a signal ended the sleep first
 * (*left, if given, says how much was left); another negative number for
 * any other failure. */
int thrd_sleep(const struct timespec *duration, struct timespec *left)
{
    if (nanosleep(duration, left) == 0)
        return 0;
    return errno == EINTR ? -1 : -2;
}

void thrd_yield(void)
{
    sched_yield();
}

/* ---- mutexes ---- */

int mtx_init(mtx_t *mutex, int type)
{
    pthread_mutexattr_t attributes;
    pthread_mutexattr_init(&attributes);
    if (type & mtx_recursive)
        pthread_mutexattr_settype(&attributes, PTHREAD_MUTEX_RECURSIVE);
    int error = pthread_mutex_init(&mutex->__mutex, &attributes);
    pthread_mutexattr_destroy(&attributes);
    mutex->__type = type;
    return error == 0 ? thrd_success : thrd_error;
}

void mtx_destroy(mtx_t *mutex)
{
    pthread_mutex_destroy(&mutex->__mutex);
}

int mtx_lock(mtx_t *mutex)
{
    return pthread_mutex_lock(&mutex->__mutex) == 0 ? thrd_success : thrd_error;
}

int mtx_trylock(mtx_t *mutex)
{
    int error = pthread_mutex_trylock(&mutex->__mutex);
    return error == 0 ? thrd_success : error == EBUSY ? thrd_busy : thrd_error;
}

/* Whether a is after b. */
static int later(const struct timespec *a, const struct timespec *b)
{
    return a->tv_sec > b->tv_sec || (a->tv_sec == b->tv_sec && a->tv_nsec >= b->tv_nsec);
}

/* There is no pthread_mutex_timedlock yet: the lock is tried, and while
 * another thread holds it, tried again a millisecond later - or sooner,
 * at the deadline - until it is taken or the deadline has passed. */
int mtx_timedlock(mtx_t *__restrict mutex, const struct timespec *__restrict deadline)
{
    for (;;) {
        int answer = mtx_trylock(mutex);
        if (answer != thrd_busy)
            return answer;
        struct timespec now;
        if (timespec_get(&now, TIME_UTC) != TIME_UTC)
            return thrd_error;
        if (later(&now, deadline))
            return thrd_timedout;
        long long rest = (long long)(deadline->tv_sec - now.tv_sec) * 1000000000LL + (deadline->tv_nsec - now.tv_nsec);
        struct timespec nap = {0, rest < 1000000 ? (long)rest : 1000000};
        nanosleep(&nap, NULL);
    }
}

int mtx_unlock(mtx_t *mutex)
{
    return pthread_mutex_unlock(&mutex->__mutex) == 0 ? thrd_success : thrd_error;
}

/* ---- conditions ---- */

int cnd_init(cnd_t *condition)
{
    int error = pthread_cond_init(condition, NULL);
    return error == 0 ? thrd_success : error == ENOMEM ? thrd_nomem : thrd_error;
}

void cnd_destroy(cnd_t *condition)
{
    pthread_cond_destroy(condition);
}

int cnd_signal(cnd_t *condition)
{
    return pthread_cond_signal(condition) == 0 ? thrd_success : thrd_error;
}

int cnd_broadcast(cnd_t *condition)
{
    return pthread_cond_broadcast(condition) == 0 ? thrd_success : thrd_error;
}

int cnd_wait(cnd_t *condition, mtx_t *mutex)
{
    return pthread_cond_wait(condition, &mutex->__mutex) == 0 ? thrd_success : thrd_error;
}

int cnd_timedwait(cnd_t *__restrict condition, mtx_t *__restrict mutex, const struct timespec *__restrict deadline)
{
    int error = pthread_cond_timedwait(condition, &mutex->__mutex, deadline);
    return error == 0 ? thrd_success : error == ETIMEDOUT ? thrd_timedout : thrd_error;
}

/* ---- thread-specific values, and once ---- */

int tss_create(tss_t *key, tss_dtor_t destructor)
{
    return pthread_key_create(key, destructor) == 0 ? thrd_success : thrd_error;
}

void tss_delete(tss_t key)
{
    pthread_key_delete(key);
}

void *tss_get(tss_t key)
{
    return pthread_getspecific(key);
}

int tss_set(tss_t key, void *value)
{
    return pthread_setspecific(key, value) == 0 ? thrd_success : thrd_error;
}

void call_once(once_flag *flag, void (*function)(void))
{
    pthread_once(flag, function);
}

/* pthread_atfork (cmake-2: CMake's FindThreads asks for it): handlers to
 * run around a fork. TheTaaJ has no fork - a program is started by
 * posix_spawn, which runs none of them - so they are never called, and
 * taking them succeeds, as POSIX asks of a system that never forks. */
int pthread_atfork(void (*prepare)(void), void (*parent)(void), void (*child)(void))
{
    (void)prepare;
    (void)parent;
    (void)child;
    return 0;
}
