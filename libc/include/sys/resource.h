/* sys/resource.h - limits on what a program may use, and what it has
 * used.
 *
 * Two limits are real here: the number of descriptors (256,
 * RLIMIT_NOFILE), and memory (RLIMIT_AS and RLIMIT_DATA, both the
 * kernel's memory limit for the process: what it may take, counted as
 * pages are touched). Memory's can be lowered with setrlimit - and the
 * programs this one starts afterwards get it too - but never raised
 * (EPERM). Every other limit is "infinite" (RLIM_INFINITY), as Linux
 * says of a limit nobody set: the stack is the size the program was
 * linked to ask for. setrlimit changes nothing else - asking for what
 * is already so succeeds, anything else is EPERM. getrusage says a
 * program's processor time, and nothing else yet. The numbers are
 * Linux's. */

#ifndef _SYS_RESOURCE_H
#define _SYS_RESOURCE_H

#include <sys/time.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef unsigned long rlim_t;

struct rlimit {
    rlim_t rlim_cur;
    rlim_t rlim_max;
};

#define RLIM_INFINITY (~0UL)
/* A limit that cannot be said in an rlim_t (POSIX): none here, every
 * limit can - so these are RLIM_INFINITY, as on Linux. */
#define RLIM_SAVED_MAX RLIM_INFINITY
#define RLIM_SAVED_CUR RLIM_INFINITY

#define RLIMIT_CPU 0
#define RLIMIT_FSIZE 1
#define RLIMIT_DATA 2
#define RLIMIT_STACK 3
#define RLIMIT_CORE 4
#define RLIMIT_RSS 5
#define RLIMIT_NPROC 6
#define RLIMIT_NOFILE 7
#define RLIMIT_MEMLOCK 8
#define RLIMIT_AS 9
/* How many there are (Linux has it; Python counts with it). */
#define RLIM_NLIMITS 10

int getrlimit(int resource, struct rlimit *limit);
int setrlimit(int resource, const struct rlimit *limit);

/* A process's priority, as nice counts it: -20 the most important, 19
 * the least, 0 the default (libc's sched.rs; journal entry 124). `who`
 * is 0 or the program itself, or a child it has not waited for. More
 * important than the program's ceiling - 0 for everything the shell
 * starts - is EACCES. Only PRIO_PROCESS; getpriority's -1 can be a
 * priority, so clear errno before it. */
#define PRIO_PROCESS 0
#define PRIO_PGRP 1
#define PRIO_USER 2
/* `who` is POSIX's id_t (sys/types.h): an unsigned int, passed as the
 * int it was (sched.rs), so a process number reads the same. */
int getpriority(int which, id_t who);
int setpriority(int which, id_t who, int priority);

/* What a program has used, as Linux lays it out - and what wait4 says
 * the child it waited for used (its processor time, J122).
 * getrusage(RUSAGE_SELF) fills ru_utime with the processor time of all
 * its threads (the kernel's CPU-time clock: clock() and times() read the
 * same), and RUSAGE_THREAD the same - the kernel counts a process's
 * time; ru_stime is 0 (no separate system time is kept), and so is
 * every count after. RUSAGE_CHILDREN: the processor time of the children
 * waited for, as ru_utime (theirs only: not what their own children
 * used). -1 with EINVAL for any other. */
struct rusage {
    struct timeval ru_utime;
    struct timeval ru_stime;
    long ru_maxrss;
    long ru_ixrss;
    long ru_idrss;
    long ru_isrss;
    long ru_minflt;
    long ru_majflt;
    long ru_nswap;
    long ru_inblock;
    long ru_oublock;
    long ru_msgsnd;
    long ru_msgrcv;
    long ru_nsignals;
    long ru_nvcsw;
    long ru_nivcsw;
};
#define RUSAGE_SELF 0
#define RUSAGE_CHILDREN (-1)
#define RUSAGE_THREAD 1
int getrusage(int who, struct rusage *usage);

#ifdef __cplusplus
}
#endif

#endif
