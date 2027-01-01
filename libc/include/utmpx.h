/* utmpx.h - the user accounting database (POSIX, XSI): who is logged
 * in, and since when (libc/c/utmpx.c).
 *
 * TheTaaJ keeps no such database: who is logged in is logind's to know
 * (K185), and it writes no utmpx file. So there is nothing to read:
 * getutxent, getutxid and getutxline give NULL with errno ENOSYS - not
 * "nobody is logged in", which may be untrue, but "this cannot be told
 * here" (a program that only loops to NULL sees an empty list) -,
 * setutxent and endutxent have nothing to do, and pututxline cannot
 * write one - NULL with ENOSYS. The layout is musl's. */
#ifndef _UTMPX_H
#define _UTMPX_H

#include <sys/time.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

struct utmpx {
    short ut_type;
    short __ut_pad1;
    pid_t ut_pid;
    char ut_line[32];
    char ut_id[4];
    char ut_user[32];
    char ut_host[256];
    struct {
        short __e_termination;
        short __e_exit;
    } ut_exit;
    int ut_session, __ut_pad2;
    struct timeval ut_tv;
    unsigned ut_addr_v6[4];
    char __unused[20];
};

#define EMPTY         0
#define RUN_LVL       1
#define BOOT_TIME     2
#define NEW_TIME      3
#define OLD_TIME      4
#define INIT_PROCESS  5
#define LOGIN_PROCESS 6
#define USER_PROCESS  7
#define DEAD_PROCESS  8

void endutxent(void);
struct utmpx *getutxent(void);
struct utmpx *getutxid(const struct utmpx *entry);
struct utmpx *getutxline(const struct utmpx *entry);
struct utmpx *pututxline(const struct utmpx *entry);
void setutxent(void);

#ifdef __cplusplus
}
#endif

#endif
