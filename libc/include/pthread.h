/* pthread.h - POSIX threads (libc/src/threads.rs).
 *
 * A program on TheTaaJ may have many threads, on every CPU at once.
 * The kernel gives each its own stack and thread pointer, and a futex
 * to sleep on; the rest is in the program:
 *
 *   threads      pthread_create, join, detach, exit, self. A thread's
 *                stack is 8 MiB unless its attributes say otherwise -
 *                reserved: only the pages it touches take memory
 *   mutexes      normal, recursive and error-checking. One nobody else
 *                wants costs one atomic instruction to take and one to
 *                give back; a thread that has to wait sleeps in the
 *                kernel. Locking a normal mutex again from the thread
 *                that holds it says EDEADLK instead of waiting for ever
 *   conditions   wait, timedwait (CLOCK_REALTIME, as POSIX says),
 *                signal, broadcast
 *   rwlocks      many readers or one writer
 *   once, keys   pthread_once; keys with destructors, run at each
 *                thread's end
 *
 * errno is per thread, and so are C++'s thread_local variables.
 *
 * The types keep the sizes they had when a program had one thread, so
 * code compiled against them then (libc++) still fits. */

#ifndef _PTHREAD_H
#define _PTHREAD_H

#include <sched.h>
#include <time.h>

/* C11's _Noreturn is C++'s [[noreturn]]. */
#if defined(__cplusplus) && !defined(_Noreturn)
#define _Noreturn [[noreturn]]
#endif

#ifdef __cplusplus
extern "C" {
#endif

typedef unsigned long pthread_t;

typedef struct {
    int kind;   /* PTHREAD_MUTEX_NORMAL, _RECURSIVE or _ERRORCHECK, and
                 * above the low 8 bits how many more times its owner
                 * holds a recursive one */
    int state;  /* 0 free; else the owner's id, and whether anyone waits */
} pthread_mutex_t;

typedef struct {
    int kind;
} pthread_mutexattr_t;

typedef struct {
    int sequence; /* moved on by every signal */
    int clock;    /* timedwait's deadlines: CLOCK_REALTIME (0) or CLOCK_MONOTONIC */
    void *mutex;  /* where a broadcast moves the waiters (K70) */
} pthread_cond_t;

typedef struct {
    int clock; /* pthread_condattr_setclock's: CLOCK_REALTIME (0) or CLOCK_MONOTONIC; 0x100: process-shared (K211) */
} pthread_condattr_t;

typedef struct {
    int detached;
    int inherit;                 /* PTHREAD_INHERIT_SCHED (0) or PTHREAD_EXPLICIT_SCHED */
    unsigned long stack_size;    /* 0: the default, 8 MiB */
    void *stack_address;         /* the program's own stack, or 0 */
    unsigned long guard_size;    /* said back; the guard is one page */
    int policy;                  /* with PTHREAD_EXPLICIT_SCHED: SCHED_OTHER, _FIFO, _RR */
    int priority;                /* and its priority (struct sched_param's) */
    long spare[2];               /* 56 bytes in all, as glibc's */
} pthread_attr_t;

/* pthread_attr_setinheritsched (threads-sched-1): the new thread's policy
 * is its creator's (the default), or the attributes'. Given before the
 * thread runs a line of the program's; pthread_create says EPERM if the
 * kernel would not (a real-time priority above the program's ceiling). */
#define PTHREAD_INHERIT_SCHED 0
#define PTHREAD_EXPLICIT_SCHED 1

typedef struct {
    int state;    /* how many read; all bits set: one writes */
    int sequence; /* moved on by every unlock */
} pthread_rwlock_t;

typedef struct {
    int unused;
} pthread_rwlockattr_t;

/* Barriers and spin locks (J59). */
typedef struct {
    unsigned count; /* how many it waits for */
    unsigned here;  /* how many are here */
    unsigned round; /* moved on as each round is let go */
} pthread_barrier_t;
typedef int pthread_barrierattr_t;
typedef int pthread_spinlock_t;
#define PTHREAD_BARRIER_SERIAL_THREAD (-1)
#define PTHREAD_PROCESS_PRIVATE 0
#define PTHREAD_PROCESS_SHARED 1

/* Cancelling (J59): deferred only - at pthread_testcancel, and in
 * pthread_cond_wait, pthread_join and sem_wait, also while they wait.
 * Cleanup handlers run as the thread ends, the last pushed first; a
 * thread cancelled in pthread_cond_wait has the mutex taken again. */
#define PTHREAD_CANCELED ((void *)-1)
#define PTHREAD_CANCEL_ENABLE 0
#define PTHREAD_CANCEL_DISABLE 1
#define PTHREAD_CANCEL_DEFERRED 0
#define PTHREAD_CANCEL_ASYNCHRONOUS 1

typedef int pthread_once_t;
typedef unsigned pthread_key_t;

#define PTHREAD_MUTEX_NORMAL 0
#define PTHREAD_MUTEX_RECURSIVE 1
#define PTHREAD_MUTEX_ERRORCHECK 2
#define PTHREAD_MUTEX_DEFAULT PTHREAD_MUTEX_NORMAL

#define PTHREAD_MUTEX_INITIALIZER {PTHREAD_MUTEX_NORMAL, 0}
#define PTHREAD_RECURSIVE_MUTEX_INITIALIZER_NP {PTHREAD_MUTEX_RECURSIVE, 0}
#define PTHREAD_COND_INITIALIZER {0}
#define PTHREAD_RWLOCK_INITIALIZER {0, 0}
#define PTHREAD_ONCE_INIT 0

#define PTHREAD_CREATE_JOINABLE 0
#define PTHREAD_CREATE_DETACHED 1

/* How many keys a program may make, and how many times the
 * destructors are run at a thread's end while values are left. */
#define PTHREAD_KEYS_MAX 128
#define PTHREAD_DESTRUCTOR_ITERATIONS 4

/* The smallest stack a thread may be given. */
#define PTHREAD_STACK_MIN 16384

int pthread_mutexattr_init(pthread_mutexattr_t *attr);
int pthread_mutexattr_destroy(pthread_mutexattr_t *attr);
int pthread_mutexattr_settype(pthread_mutexattr_t *attr, int kind);
int pthread_mutexattr_gettype(const pthread_mutexattr_t *attr, int *kind);
/* Robust mutexes (J59; between programs K211): a thread that ends
 * holding one - however it ends - leaves it to the next locker with
 * EOWNERDEAD, who says it consistent again - or unlocks it, and it is
 * ENOTRECOVERABLE for good. */
#define PTHREAD_MUTEX_STALLED 0
#define PTHREAD_MUTEX_ROBUST 1
int pthread_mutexattr_setrobust(pthread_mutexattr_t *attr, int robust);
int pthread_mutexattr_getrobust(const pthread_mutexattr_t *attr, int *robust);
/* PTHREAD_PROCESS_SHARED (K211): a mutex or condition in a memory object
 * two programs map works between them (the kernel's shared futexes).
 * A mutex's owner is the kernel's thread number, so a recursive,
 * error-checking or robust one works between programs too; a robust
 * one whose owner is killed, faults or execs is marked "owner died" by
 * the kernel (ROBUST_LIST_SET), and its next locker gets EOWNERDEAD. */
int pthread_mutexattr_setpshared(pthread_mutexattr_t *attr, int shared);
int pthread_mutexattr_getpshared(const pthread_mutexattr_t *attr, int *shared);
int pthread_mutex_consistent(pthread_mutex_t *mutex);

int pthread_mutex_init(pthread_mutex_t *mutex, const pthread_mutexattr_t *attr);
int pthread_mutex_destroy(pthread_mutex_t *mutex);
int pthread_mutex_lock(pthread_mutex_t *mutex);
int pthread_mutex_trylock(pthread_mutex_t *mutex);
/* pthread_mutex_lock, waiting only until `deadline` (a time of day,
 * CLOCK_REALTIME's): ETIMEDOUT then. Taken at once if it is free,
 * whatever the deadline; EINVAL for a deadline's nanoseconds outside
 * 0..999999999 when there is waiting to do. */
int pthread_mutex_timedlock(pthread_mutex_t *__restrict mutex, const struct timespec *__restrict deadline);
int pthread_mutex_unlock(pthread_mutex_t *mutex);

int pthread_condattr_init(pthread_condattr_t *attr);
int pthread_condattr_destroy(pthread_condattr_t *attr);
/* The clock pthread_cond_timedwait's deadlines are in: CLOCK_REALTIME
 * (the default) or CLOCK_MONOTONIC (not moved by setting the date). */
int pthread_condattr_setclock(pthread_condattr_t *attr, clockid_t clock);
int pthread_condattr_getclock(const pthread_condattr_t *attr, clockid_t *clock);
int pthread_condattr_setpshared(pthread_condattr_t *attr, int shared);
int pthread_condattr_getpshared(const pthread_condattr_t *attr, int *shared);
int pthread_cond_init(pthread_cond_t *cond, const pthread_condattr_t *attr);
int pthread_cond_destroy(pthread_cond_t *cond);
int pthread_cond_signal(pthread_cond_t *cond);
int pthread_cond_broadcast(pthread_cond_t *cond);
int pthread_cond_wait(pthread_cond_t *cond, pthread_mutex_t *mutex);
int pthread_cond_timedwait(pthread_cond_t *cond, pthread_mutex_t *mutex, const struct timespec *deadline);

int pthread_rwlock_init(pthread_rwlock_t *lock, const pthread_rwlockattr_t *attr);
int pthread_rwlock_destroy(pthread_rwlock_t *lock);
int pthread_rwlock_rdlock(pthread_rwlock_t *lock);
int pthread_rwlock_tryrdlock(pthread_rwlock_t *lock);
int pthread_rwlock_wrlock(pthread_rwlock_t *lock);
int pthread_rwlock_trywrlock(pthread_rwlock_t *lock);
int pthread_rwlock_unlock(pthread_rwlock_t *lock);

int pthread_once(pthread_once_t *once, void (*function)(void));

/* Handlers for around a fork. There is no fork here (posix_spawn runs
 * none of them), so they are taken and never called. */
int pthread_atfork(void (*prepare)(void), void (*parent)(void), void (*child)(void));

int pthread_key_create(pthread_key_t *key, void (*destructor)(void *));
int pthread_key_delete(pthread_key_t key);
void *pthread_getspecific(pthread_key_t key);
int pthread_setspecific(pthread_key_t key, const void *value);

int pthread_attr_init(pthread_attr_t *attr);
int pthread_attr_destroy(pthread_attr_t *attr);
int pthread_attr_setdetachstate(pthread_attr_t *attr, int state);
int pthread_attr_getdetachstate(const pthread_attr_t *attr, int *state);
int pthread_attr_setstacksize(pthread_attr_t *attr, unsigned long size);
int pthread_attr_getstacksize(const pthread_attr_t *attr, unsigned long *size);
int pthread_attr_setstack(pthread_attr_t *attr, void *address, unsigned long size);
int pthread_attr_getstack(const pthread_attr_t *attr, void **address, unsigned long *size);
int pthread_attr_setguardsize(pthread_attr_t *attr, unsigned long size);
int pthread_attr_getguardsize(const pthread_attr_t *attr, unsigned long *size);
int pthread_attr_setinheritsched(pthread_attr_t *attr, int inherit);
int pthread_attr_getinheritsched(const pthread_attr_t *attr, int *inherit);
int pthread_attr_setschedpolicy(pthread_attr_t *attr, int policy);
int pthread_attr_getschedpolicy(const pthread_attr_t *attr, int *policy);
int pthread_attr_setschedparam(pthread_attr_t *attr, const struct sched_param *param);
int pthread_attr_getschedparam(const pthread_attr_t *attr, struct sched_param *param);
/* thread's attributes now: detached or not, and where its stack is
 * (the main thread's too). Not POSIX: glibc's (_np), which Rust's std
 * and others use. */
int pthread_getattr_np(pthread_t thread, pthread_attr_t *attr);

/* One thread's CPUs, and its policy and priority: see sched.h. Error
 * numbers, not errno. */
int pthread_setaffinity_np(pthread_t thread, size_t size, const cpu_set_t *set);
int pthread_getaffinity_np(pthread_t thread, size_t size, cpu_set_t *set);
int pthread_setschedparam(pthread_t thread, int policy, const struct sched_param *param);
int pthread_getschedparam(pthread_t thread, int *policy, struct sched_param *param);
/* A new priority in the policy `thread` has (0 for SCHED_OTHER). */
int pthread_setschedprio(pthread_t thread, int priority);

pthread_t pthread_self(void);
int pthread_equal(pthread_t a, pthread_t b);
int pthread_create(pthread_t *thread, const pthread_attr_t *attr, void *(*start)(void *), void *argument);
int pthread_join(pthread_t thread, void **result);
int pthread_detach(pthread_t thread);
_Noreturn void pthread_exit(void *result);

int pthread_barrier_init(pthread_barrier_t *barrier, const pthread_barrierattr_t *attr, unsigned count);
int pthread_barrier_destroy(pthread_barrier_t *barrier);
int pthread_barrier_wait(pthread_barrier_t *barrier);
int pthread_barrierattr_init(pthread_barrierattr_t *attr);
int pthread_barrierattr_destroy(pthread_barrierattr_t *attr);
int pthread_spin_init(pthread_spinlock_t *lock, int shared);
int pthread_spin_destroy(pthread_spinlock_t *lock);
int pthread_spin_lock(pthread_spinlock_t *lock);
int pthread_spin_trylock(pthread_spinlock_t *lock);
int pthread_spin_unlock(pthread_spinlock_t *lock);
int pthread_cancel(pthread_t thread);
void pthread_testcancel(void);

struct __taaj_cleanup {
    void (*routine)(void *);
    void *argument;
    struct __taaj_cleanup *next;
};
void __taaj_cleanup_push(struct __taaj_cleanup *record, void (*routine)(void *), void *argument);
void __taaj_cleanup_pop(struct __taaj_cleanup *record, int execute);
/* A pair, in one block, as POSIX has them. */
#define pthread_cleanup_push(routine, argument) \
    do { \
        struct __taaj_cleanup __taaj_cleanup_record; \
        __taaj_cleanup_push(&__taaj_cleanup_record, (routine), (argument));
#define pthread_cleanup_pop(execute) \
        __taaj_cleanup_pop(&__taaj_cleanup_record, (execute)); \
    } while (0)
int pthread_setcancelstate(int state, int *old);
int pthread_setcanceltype(int type, int *old);
/* Signal 0: is the thread there? Others go to the process (TheTaaJ's
 * signals are a process's). Declared in signal.h too, as POSIX has it. */
int pthread_kill(pthread_t thread, int signal);
/* TheTaaJ: the most threads this process has had at once, the first
 * among them (webkit-1's jsc thread check). libc has room for 64. */
unsigned taaj_threads_peak(void);

#ifdef __cplusplus
}
#endif

#endif
