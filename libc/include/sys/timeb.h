/* sys/timeb.h - ftime, the time of day to the millisecond: obsolescent
 * (POSIX.1-2008 dropped it; clock_gettime replaces it), but old ports
 * still call it. libc/c/time.c. */
#ifndef _SYS_TIMEB_H
#define _SYS_TIMEB_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

struct timeb {
    time_t time;            /* seconds since 1970 */
    unsigned short millitm; /* and milliseconds, 0 to 999 */
    short timezone;         /* minutes west of Greenwich: always 0, as glibc's */
    short dstflag;          /* daylight time: always 0, as glibc's */
};

/* Fills *tp from clock_gettime(CLOCK_REALTIME); always 0. */
int ftime(struct timeb *tp);

#ifdef __cplusplus
}
#endif

#endif
