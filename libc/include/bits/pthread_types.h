/* bits/pthread_types.h - the threads' types (pthread.h says what each
 * is for): here so that sys/types.h gives them too, as POSIX says, with
 * pthread.h's functions only in pthread.h. The types keep the sizes
 * they had when a program had one thread, so code compiled against them
 * then (libc++) still fits. */
#ifndef _BITS_PTHREAD_TYPES_H
#define _BITS_PTHREAD_TYPES_H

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

typedef struct {
    int state;    /* how many read; all bits set: one writes */
    int sequence; /* moved on by every unlock */
} pthread_rwlock_t;

typedef struct {
    int unused;
} pthread_rwlockattr_t;

typedef struct {
    unsigned count; /* how many it waits for */
    unsigned here;  /* how many are here */
    unsigned round; /* moved on as each round is let go */
} pthread_barrier_t;

typedef int pthread_barrierattr_t;

typedef int pthread_spinlock_t;

typedef int pthread_once_t;

typedef unsigned pthread_key_t;

#endif
