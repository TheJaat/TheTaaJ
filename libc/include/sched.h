/* sched.h - giving the processor up, and choosing the CPUs and the
 * policy a program runs with (libc's sched.rs; journal entry 124).
 *
 * SCHED_OTHER's priority is 0: how important a program is, is its nice
 * value (setpriority, nice). SCHED_FIFO and SCHED_RR are the kernel's
 * real-time class (K253, 1..99), within the caller's ceiling - EPERM for
 * anything the shell starts. SCHED_RR's threads of one real-time
 * priority take turns each slice - sched_rr_get_interval says it
 * (20 ms); SCHED_FIFO's do not: one runs until it blocks, yields or a
 * more important one wants the CPU. Each reads back as set. A program
 * posix_spawn starts inherits its starter's policy and priority unless
 * the scheduling attributes say otherwise (spawn.h). A cpu_set_t
 * holds CPU_SETSIZE (1024, as glibc's) CPUs; the kernel has up to 256,
 * all of which can be named (K258, call::SCHED_AFFINITY). */

#ifndef _SCHED_H
#define _SCHED_H

#include <stddef.h>
#include <sys/types.h>
/* struct timespec, for sched_rr_get_interval (POSIX: sched.h shall
 * define it as time.h does). */
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Lets the kernel run something else now; this program carries on at
 * its next turn. Always 0. */
int sched_yield(void);

#define SCHED_OTHER 0
#define SCHED_FIFO 1
#define SCHED_RR 2

struct sched_param {
    int sched_priority;
};

int sched_setscheduler(pid_t pid, int policy, const struct sched_param *param);
int sched_getscheduler(pid_t pid);
int sched_setparam(pid_t pid, const struct sched_param *param);
int sched_getparam(pid_t pid, struct sched_param *param);
int sched_get_priority_max(int policy);
int sched_get_priority_min(int policy);
/* The slice after which a thread of `pid` (0: the caller) gives the CPU
 * to another of its priority waiting. 0, or -1 with errno: ESRCH for
 * nobody this program can reach, EINVAL for no `interval`. */
int sched_rr_get_interval(pid_t pid, struct timespec *interval);

#define CPU_SETSIZE 1024
#define __CPU_BITS (8 * sizeof(unsigned long))
typedef struct {
    unsigned long __bits[CPU_SETSIZE / __CPU_BITS];
} cpu_set_t;

static inline int __cpu_count(const cpu_set_t *set)
{
    int count = 0;
    for (size_t i = 0; i < CPU_SETSIZE / __CPU_BITS; i++)
        count += __builtin_popcountl(set->__bits[i]);
    return count;
}

static inline void __cpu_zero(cpu_set_t *set)
{
    for (size_t i = 0; i < CPU_SETSIZE / __CPU_BITS; i++)
        set->__bits[i] = 0;
}

#define CPU_ZERO(set) __cpu_zero(set)
#define CPU_SET(cpu, set) \
    ((size_t)(cpu) < CPU_SETSIZE ? ((set)->__bits[(size_t)(cpu) / __CPU_BITS] |= 1UL << ((size_t)(cpu) % __CPU_BITS)) : 0)
#define CPU_CLR(cpu, set) \
    ((size_t)(cpu) < CPU_SETSIZE ? ((set)->__bits[(size_t)(cpu) / __CPU_BITS] &= ~(1UL << ((size_t)(cpu) % __CPU_BITS))) : 0)
#define CPU_ISSET(cpu, set) \
    ((size_t)(cpu) < CPU_SETSIZE && (((set)->__bits[(size_t)(cpu) / __CPU_BITS] >> ((size_t)(cpu) % __CPU_BITS)) & 1UL))
#define CPU_COUNT(set) __cpu_count(set)

/* The CPUs a thread may run on: pid 0 is the calling thread, a child's
 * pid every thread of the child. */
int sched_setaffinity(pid_t pid, size_t size, const cpu_set_t *set);
int sched_getaffinity(pid_t pid, size_t size, cpu_set_t *set);

#ifdef __cplusplus
}
#endif

#endif
