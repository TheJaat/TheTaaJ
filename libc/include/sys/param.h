/* sys/param.h - old BSD names for the system's limits, which programs
 * written on Linux and the BSDs still include (K264: Python's osdefs.h,
 * for MAXPATHLEN). Each is the newer header's limit under its old name. */
#ifndef _SYS_PARAM_H
#define _SYS_PARAM_H

#include <limits.h>

#define MAXPATHLEN PATH_MAX           /* a path, its zero byte included */
#define MAXSYMLINKS 40                /* links followed in one path (as Linux) */
#define MAXHOSTNAMELEN 64             /* a host's name, its zero byte included (as Linux) */
#define NBBY 8                        /* bits in a byte */

#ifndef MIN
#define MIN(a, b) (((a) < (b)) ? (a) : (b))
#endif
#ifndef MAX
#define MAX(a, b) (((a) > (b)) ? (a) : (b))
#endif
#define howmany(x, y) (((x) + ((y) - 1)) / (y))
#define roundup(x, y) ((((x) + ((y) - 1)) / (y)) * (y))

#endif
