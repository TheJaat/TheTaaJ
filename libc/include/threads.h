/* threads.h - C11's threads: the same threads, locks, conditions and
 * thread-specific values as pthread.h, under C's own names (J86). Each is
 * the pthread one underneath (libc/c/threads.c): a thrd_t is a pthread_t,
 * and the two may be mixed in one program.
 *
 * Deadlines (mtx_timedlock, cnd_timedwait) are times of day, TIME_UTC:
 * timespec_get(&t, TIME_UTC), plus how long to wait. */
#ifndef _THREADS_H
#define _THREADS_H

#include <pthread.h>
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef pthread_t thrd_t;
typedef int (*thrd_start_t)(void *);

/* A mutex, and what kind it is: mtx_timedlock needs to know. */
typedef struct {
    pthread_mutex_t __mutex;
    int __type;
} mtx_t;

typedef pthread_cond_t cnd_t;
typedef pthread_key_t tss_t;
typedef void (*tss_dtor_t)(void *);
typedef pthread_once_t once_flag;

#define ONCE_FLAG_INIT PTHREAD_ONCE_INIT
#define TSS_DTOR_ITERATIONS PTHREAD_DESTRUCTOR_ITERATIONS

/* C23 makes thread_local a keyword; before it, this header gives it. */
#if !defined(__cplusplus) && (!defined(__STDC_VERSION__) || __STDC_VERSION__ < 202311L)
#define thread_local _Thread_local
#endif

/* What the functions return - musl's values. */
enum {
    thrd_success = 0,
    thrd_busy = 1,
    thrd_error = 2,
    thrd_nomem = 3,
    thrd_timedout = 4,
};

/* Kinds of mutex, which mtx_init takes or-ed together. */
enum {
    mtx_plain = 0,
    mtx_recursive = 1,
    mtx_timed = 2,
};

int thrd_create(thrd_t *thread, thrd_start_t start, void *argument);
thrd_t thrd_current(void);
int thrd_equal(thrd_t a, thrd_t b);
int thrd_detach(thrd_t thread);
int thrd_join(thrd_t thread, int *result);
__attribute__((__noreturn__)) void thrd_exit(int result);
int thrd_sleep(const struct timespec *duration, struct timespec *left);
void thrd_yield(void);

int mtx_init(mtx_t *mutex, int type);
void mtx_destroy(mtx_t *mutex);
int mtx_lock(mtx_t *mutex);
int mtx_trylock(mtx_t *mutex);
int mtx_timedlock(mtx_t *__restrict mutex, const struct timespec *__restrict deadline);
int mtx_unlock(mtx_t *mutex);

int cnd_init(cnd_t *condition);
void cnd_destroy(cnd_t *condition);
int cnd_signal(cnd_t *condition);
int cnd_broadcast(cnd_t *condition);
int cnd_wait(cnd_t *condition, mtx_t *mutex);
int cnd_timedwait(cnd_t *__restrict condition, mtx_t *__restrict mutex, const struct timespec *__restrict deadline);

int tss_create(tss_t *key, tss_dtor_t destructor);
void tss_delete(tss_t key);
void *tss_get(tss_t key);
int tss_set(tss_t key, void *value);

void call_once(once_flag *flag, void (*function)(void));

#ifdef __cplusplus
}
#endif

#endif
