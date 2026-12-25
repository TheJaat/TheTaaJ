/* sys/times.h - the processor time a program has used, in clock ticks
 * (sysconf(_SC_CLK_TCK) a second). libc/src/system.rs. */
#ifndef _SYS_TIMES_H
#define _SYS_TIMES_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

struct tms {
    clock_t tms_utime;  /* the program's processor time, all its threads */
    clock_t tms_stime;  /* the kernel's for it: counted in tms_utime (0) */
    clock_t tms_cutime; /* its children's that it waited for (J122): their
                         * own, not their children's */
    clock_t tms_cstime; /* (0) */
};

/* Fills *buffer (if not null) and returns the ticks since the system
 * started: a time only differences of which mean anything. */
clock_t times(struct tms *buffer);

#ifdef __cplusplus
}
#endif

#endif
