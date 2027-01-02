/* time.h - the time, in seconds, and the calendar.
 *
 * TheTaaJ has no clock that knows the date yet, so time() counts the
 * seconds since the system started, not since 1 January 1970: the dates
 * made from it fall in January 1970. There are no time zones: localtime
 * is gmtime. (libc/src/system.rs, libc/c/time.c) */
#ifndef _TIME_H
#define _TIME_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stddef.h>

#ifndef _TIME_T_DEFINED
#define _TIME_T_DEFINED
/* 64 bits on every machine: long on the 64-bit ones, long long on i686
 * (K175), so that 2038 is no limit there either. */
#if __SIZEOF_LONG__ == 4
typedef long long time_t;
#else
typedef long time_t;
#endif
#endif

struct tm {
    int tm_sec;   /* 0 to 59 */
    int tm_min;   /* 0 to 59 */
    int tm_hour;  /* 0 to 23 */
    int tm_mday;  /* 1 to 31 */
    int tm_mon;   /* 0 to 11 */
    int tm_year;  /* years since 1900 */
    int tm_wday;  /* 0 to 6, Sunday 0 */
    int tm_yday;  /* 0 to 365 */
    int tm_isdst; /* always 0 here */
};

/* The seconds, also stored in *t if t is not NULL. */
time_t time(time_t *t);

/* The calendar date and time of a count of seconds: into memory the
 * library keeps (the next call overwrites it), or the _r versions,
 * into out. */
struct tm *gmtime(const time_t *when);
struct tm *localtime(const time_t *when);
struct tm *gmtime_r(const time_t *when, struct tm *out);
struct tm *localtime_r(const time_t *when, struct tm *out);

/* The calendar back into seconds: the inverse of localtime (which is
 * gmtime here). The fields may be out of range - 32 January, -1
 * seconds - and are put right, in *t too. -1 if the time cannot be
 * held. (time.c) */
time_t mktime(struct tm *t);
/* mktime in UTC, not in the zone (libc-gaps-1): tm_isdst is ignored and
 * set 0. (time.c) */
time_t timegm(struct tm *t);

/* end - start, in seconds. */
double difftime(time_t end, time_t start);

/* The time and date as text, by a format like printf's: %Y-%m-%d is
 * 2026-11-22. Writes at most `size` bytes with the zero; returns how
 * many it wrote without it, or 0 if they did not fit. All of C99's
 * conversions, with "C"'s English names. (time.c) */
size_t strftime(char *to, size_t size, const char *format, const struct tm *t);
/* strftime the other way: text, read by a format, into a struct tm
 * (J86; musl's). Returns where reading stopped, or NULL. */
char *strptime(const char *text, const char *format, struct tm *t);

/* Time zones (J103): tzset reads TZ - a POSIX TZ string, or a zone
 * file's name under /share/zoneinfo - and sets tzname, timezone and
 * daylight; without TZ the zone is UTC. (time.c) */
void tzset(void);
extern char *tzname[2];
extern long timezone;
extern int daylight;

/* "Sun Nov 22 17:40:00 2026\n": asctime of a calendar time, ctime of
 * seconds. The string is the library's, overwritten by the next call. */
char *asctime(const struct tm *t);
char *ctime(const time_t *when);
/* The same into `text`, at least 26 bytes (POSIX); NULL with EOVERFLOW
 * if the year needs more (libc/c/posix.c). */
char *asctime_r(const struct tm *t, char *text);
char *ctime_r(const time_t *when, char *text);

/* strftime in a given locale (POSIX 2008): both of TheTaaJ's locales
 * write dates alike (locale.h; libc/c/locale_l.c). */
#include <bits/locale_t.h>
size_t strftime_l(char *to, size_t size, const char *format, const struct tm *t, locale_t locale);

/* getdate (XSI): a date a user wrote, read by the templates in the file
 * DATEMSK names; NULL and getdate_err (1-8) when it cannot. Static
 * storage, overwritten by the next call. libc/c/getdate.c says how the
 * missing fields are filled in. */
#if defined(_XOPEN_SOURCE) || defined(_GNU_SOURCE) /* old getdate.y's have another getdate */
extern int getdate_err;
struct tm *getdate(const char *text);
#endif

/* The processor time the program has used, all its threads together,
 * in units of CLOCKS_PER_SEC a second: CLOCK_PROCESS_CPUTIME_ID's time.
 * (system.rs) Defined once, whichever header comes first (sys/types.h
 * too, as libc++ 23 includes both). */
#ifndef _CLOCK_T_DEFINED
#define _CLOCK_T_DEFINED
typedef long clock_t;
#endif
#define CLOCKS_PER_SEC 1000000L
clock_t clock(void);

/* Seconds and nanoseconds. */
struct timespec {
    time_t tv_sec;
    long tv_nsec;
};

/* clock_gettime(clock, t): the time on one of three clocks, to the
 * nanosecond the CPU's counter gives: CLOCK_REALTIME, since 1970 (UTC,
 * from the real-time clock at boot); CLOCK_MONOTONIC, since the system
 * started; or CLOCK_PROCESS_CPUTIME_ID, the CPU time this program has
 * used, all its threads together. None is ever set back. 0, or -1 with
 * errno EINVAL for another clock. (system.rs) */
#ifndef __TAAJ_CLOCKID_T /* sys/types.h has them too */
#define __TAAJ_CLOCKID_T
typedef int clockid_t;
typedef void *timer_t;
#endif
#define CLOCK_REALTIME  0
#define CLOCK_MONOTONIC 1
#define CLOCK_PROCESS_CPUTIME_ID 2
int clock_gettime(clockid_t clock, struct timespec *t);
/* clock_getres(clock, t): how fine the clock's steps are: a nanosecond
 * for each of the three (each is counted from the CPU's counter in
 * nanoseconds). `t` may be null. 0, or -1 with EINVAL. (system.rs) */
int clock_getres(clockid_t clock, struct timespec *t);
/* clock_settime: setting the time of day is the system handle's (K156:
 * init's, and the network time service's, with its own call), which
 * programs are not given - so EPERM for CLOCK_REALTIME, and EINVAL for
 * the clocks nobody sets (CLOCK_MONOTONIC, CPU time), a bad clock or a
 * bad time. (libc/c/posix.c) */
int clock_settime(clockid_t clock, const struct timespec *t);
/* clock_getcpuclockid(pid, &clock): the clock of a process's CPU time -
 * this program's (pid 0 or its own), CLOCK_PROCESS_CPUTIME_ID; another
 * program's is not readable this way (EPERM). (libc/c/posix.c) */
#ifndef __TAAJ_PID_T
#define __TAAJ_PID_T
typedef int pid_t;
#endif
int clock_getcpuclockid(pid_t pid, clockid_t *clock);

/* timespec_get(t, TIME_UTC): C11's way to the same time as
 * CLOCK_REALTIME. Returns TIME_UTC, or 0 for another base. */
#define TIME_UTC 1
int timespec_get(struct timespec *t, int base);

/* Sleeps for at least *wanted, to the nanosecond the kernel's one-shot
 * timer gives (journal entry 128; it was whole 10 ms ticks before). A
 * signal handler cuts it short: -1 with EINTR, the time not slept in
 * *left if given. */
int nanosleep(const struct timespec *wanted, struct timespec *left);

/* nanosleep on CLOCK_MONOTONIC or CLOCK_REALTIME; with TIMER_ABSTIME,
 * until *wanted on that clock. Returns an error number, not -1: EINTR
 * (with *left set if relative), or EINVAL. */
#define TIMER_ABSTIME 1
int clock_nanosleep(clockid_t clock, int flags, const struct timespec *wanted, struct timespec *left);

/* POSIX timers (libc's timers.rs, K191): up to 32 a program, apart from
 * alarm() and setitimer(). Each notifies as its sigevent says:
 * SIGEV_SIGNAL (NULL: SIGALRM) sends the signal to the process;
 * SIGEV_THREAD calls the function on libc's one timer thread, one call
 * at a time; SIGEV_NONE does nothing (timer_gettime counts down).
 * timer_getoverrun: the intervals missed at the last ring. */
struct sigevent;
struct itimerspec {
    struct timespec it_interval; /* then every this long; 0: once */
    struct timespec it_value;    /* first after this long; 0: stopped */
};
int timer_create(clockid_t clock, struct sigevent *event, timer_t *timer);
int timer_settime(timer_t timer, int flags, const struct itimerspec *new_value, struct itimerspec *old_value);
int timer_gettime(timer_t timer, struct itimerspec *now);
int timer_getoverrun(timer_t timer);
int timer_delete(timer_t timer);

#ifdef __cplusplus
}
#endif

#endif
