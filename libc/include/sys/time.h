/* sys/time.h - the time to a finer grain than seconds. */
#ifndef _SYS_TIME_H
#define _SYS_TIME_H

#ifdef __cplusplus
extern "C" {
#endif

#include <sys/types.h> /* suseconds_t */
#include <time.h>

struct timeval {
    time_t tv_sec; /* seconds (since the system started: see time.h); a
                    * time_t, 64 bits on i686 as everywhere (K175) - on the
                    * 64-bit machines the long it always was */
    suseconds_t tv_usec; /* and microseconds: here, in steps of a tick, 10 ms */
};

/* The time now into *tv. The time zone is ignored (POSIX says to pass
 * NULL). Returns 0. */
int gettimeofday(struct timeval *tv, void *tz);

/* Interval timers (libc's timers.rs): ITIMER_REAL only, SIGALRM after
 * it_value and then every it_interval, exact to the kernel's one-shot
 * timer. The same alarm as alarm() and timer_create's: setting one
 * replaces the others. ITIMER_VIRTUAL and ITIMER_PROF are EINVAL. */
#define ITIMER_REAL    0
#define ITIMER_VIRTUAL 1
#define ITIMER_PROF    2
struct itimerval {
    struct timeval it_interval;
    struct timeval it_value;
};
int setitimer(int which, const struct itimerval *new_value, struct itimerval *old_value);
int getitimer(int which, struct itimerval *now);

/* The BSD macros on struct timeval, as glibc and musl have them (and
 * Fontconfig uses): whether one is set, setting one to zero, comparing
 * two with CMP (any of < <= > >= == !=, seconds first), and the sum and
 * difference of two (tv_usec kept within 0..999999, given values that
 * are). */
#define timerisset(tvp) ((tvp)->tv_sec || (tvp)->tv_usec)
#define timerclear(tvp) ((tvp)->tv_sec = 0, (tvp)->tv_usec = 0)
#define timercmp(a, b, CMP) \
    (((a)->tv_sec == (b)->tv_sec) ? ((a)->tv_usec CMP (b)->tv_usec) : ((a)->tv_sec CMP (b)->tv_sec))
#define timeradd(a, b, result) \
    do { \
        (result)->tv_sec = (a)->tv_sec + (b)->tv_sec; \
        (result)->tv_usec = (a)->tv_usec + (b)->tv_usec; \
        if ((result)->tv_usec >= 1000000) { \
            ++(result)->tv_sec; \
            (result)->tv_usec -= 1000000; \
        } \
    } while (0)
#define timersub(a, b, result) \
    do { \
        (result)->tv_sec = (a)->tv_sec - (b)->tv_sec; \
        (result)->tv_usec = (a)->tv_usec - (b)->tv_usec; \
        if ((result)->tv_usec < 0) { \
            --(result)->tv_sec; \
            (result)->tv_usec += 1000000; \
        } \
    } while (0)

/* Marks the file changed now, with times null; with times, fails with
 * EPERM (sys/stat.h says why). */
int utimes(const char *path, const struct timeval times[2]);

#ifdef __cplusplus
}
#endif

/* select, as Linux's sys/time.h brings it. */
#include <sys/select.h>

#endif
