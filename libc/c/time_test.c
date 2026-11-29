/* time_test.c - time zones (time.c, J103) against the host's, on the host.
 *
 * glibc reads TZ the way POSIX says, as time.c does: with the same TZ,
 * localtime, mktime, tzname, timezone, daylight and strftime's %z and %Z
 * must agree, for every zone below and times from 1971 to 2096 (glibc
 * has no daylight time before 1970 in a TZ string's zone; POSIX does). time.c
 * is built with its names prefixed taaj_; our struct tm is the first
 * nine ints of glibc's, so both fill the same one.
 *
 * Where POSIX leaves the answer to the library - mktime of a time in the
 * hour that happens twice, with tm_isdst -1 - either answer is taken, as
 * long as it is that local time. */

#define _DEFAULT_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

struct tm *taaj_localtime_r(const time_t *when, struct tm *out);
time_t taaj_mktime(struct tm *t);
void taaj_tzset(void);
size_t taaj_strftime(char *to, size_t size, const char *format, const struct tm *t);
extern char *taaj_tzname[2];
extern long taaj_timezone;
extern int taaj_daylight;

/* time.c's lock, built against our pthread.h, whose mutex is not glibc's:
 * its two calls come here (the Makefile renames them), a spin on the
 * mutex's first int. */
int time_test_lock(int *mutex)
{
    while (__atomic_exchange_n(mutex, 1, __ATOMIC_ACQUIRE))
        ;
    return 0;
}

int time_test_unlock(int *mutex)
{
    __atomic_store_n(mutex, 0, __ATOMIC_RELEASE);
    return 0;
}

static long checks, failures;

static void fail(const char *zone, const char *what)
{
    if (failures++ < 30)
        printf("TZ=\"%s\": %s\n", zone, what);
}

static int same_tm(const struct tm *a, const struct tm *b)
{
    return a->tm_sec == b->tm_sec && a->tm_min == b->tm_min && a->tm_hour == b->tm_hour && a->tm_mday == b->tm_mday &&
           a->tm_mon == b->tm_mon && a->tm_year == b->tm_year && a->tm_wday == b->tm_wday && a->tm_yday == b->tm_yday &&
           a->tm_isdst == b->tm_isdst;
}

static uint64_t seed = 0x6a09e667f3bcc909ull;
static uint64_t next(void)
{
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    return seed;
}

static void zone(const char *tz)
{
    char line[256];
    setenv("TZ", tz, 1);
    tzset();
    taaj_tzset();
    checks++;
    if (taaj_timezone != timezone || taaj_daylight != daylight || strcmp(taaj_tzname[0], tzname[0]) != 0 ||
        (daylight && strcmp(taaj_tzname[1], tzname[1]) != 0)) {
        snprintf(line, sizeof line, "tzset: ours %ld %d %s/%s, the host's %ld %d %s/%s", taaj_timezone, taaj_daylight,
                 taaj_tzname[0], taaj_tzname[1], timezone, daylight, tzname[0], tzname[1]);
        fail(tz, line);
    }
    for (int round = 0; round < 20000; round++) {
        /* From 1971 to 2096: past a 32-bit time_t's end too. Not before
         * 1970: glibc keeps a TZ string's daylight time rules from 1970
         * on, and gives earlier years none; POSIX, musl and time.c keep
         * them every year. */
        time_t when = 31536000 + (time_t)(next() % 4000000000ull);
        struct tm ours, theirs;
        memset(&ours, 0, sizeof ours);
        taaj_localtime_r(&when, &ours);
        localtime_r(&when, &theirs);
        checks++;
        if (!same_tm(&ours, &theirs)) {
            snprintf(line, sizeof line, "localtime(%ld): ours %04d-%02d-%02d %02d:%02d:%02d dst %d, the host's %04d-%02d-%02d %02d:%02d:%02d dst %d",
                     (long)when, ours.tm_year + 1900, ours.tm_mon + 1, ours.tm_mday, ours.tm_hour, ours.tm_min, ours.tm_sec,
                     ours.tm_isdst, theirs.tm_year + 1900, theirs.tm_mon + 1, theirs.tm_mday, theirs.tm_hour, theirs.tm_min,
                     theirs.tm_sec, theirs.tm_isdst);
            fail(tz, line);
            continue;
        }
        char a[64], b[64];
        taaj_strftime(a, sizeof a, "%z %Z", &ours);
        strftime(b, sizeof b, "%z %Z", &theirs);
        checks++;
        if (strcmp(a, b) != 0) {
            snprintf(line, sizeof line, "strftime %%z %%Z at %ld: ours \"%s\", the host's \"%s\"", (long)when, a, b);
            fail(tz, line);
        }
        /* mktime back, with tm_isdst unknown, as found, and the other
         * way; and with fields out of range. */
        for (int how = 0; how < 4; how++) {
            struct tm in = theirs;
            if (how == 0)
                in.tm_isdst = -1;
            else if (how == 2)
                in.tm_isdst = !in.tm_isdst;
            else if (how == 3) {
                in.tm_isdst = -1;
                in.tm_mday += (int)(next() % 61) - 30;
                in.tm_hour += (int)(next() % 61) - 30;
                in.tm_min += (int)(next() % 200) - 100;
            }
            struct tm o = in, t = in;
            time_t mine = taaj_mktime(&o), host = mktime(&t);
            checks++;
            if (mine == host && same_tm(&o, &t))
                continue;
            /* Either reading of the hour that happens twice. */
            if (in.tm_isdst < 0 && o.tm_isdst != t.tm_isdst && o.tm_year == t.tm_year && o.tm_mon == t.tm_mon && o.tm_mday == t.tm_mday &&
                o.tm_hour == t.tm_hour && o.tm_min == t.tm_min && o.tm_sec == t.tm_sec)
                continue; /* the same local time, read as each of the two */
            snprintf(line, sizeof line, "mktime(%04d-%02d-%02d %02d:%02d:%02d dst %d): ours %ld (%02d:%02d dst %d), the host's %ld (%02d:%02d dst %d)",
                     in.tm_year + 1900, in.tm_mon + 1, in.tm_mday, in.tm_hour, in.tm_min, in.tm_sec, in.tm_isdst, (long)mine,
                     o.tm_hour, o.tm_min, o.tm_isdst, (long)host, t.tm_hour, t.tm_min, t.tm_isdst);
            fail(tz, line);
        }
    }
}

int main(void)
{
    static const char *const zones[] = {
        "UTC0",
        "IST-5:30",
        "EST5EDT,M3.2.0,M11.1.0",
        /* Not "EST5EDT", daylight time without rules: time.c gives it
         * America's rules now, M3.2.0,M11.1.0 (as above); glibc reads
         * /usr/share/zoneinfo/posixrules, New York's history. */
        "CET-1CEST,M3.5.0,M10.5.0/3",
        "AEST-10AEDT,M10.1.0,M4.1.0/3",
        "NZST-12NZDT,M9.5.0,M4.1.0/3",
        "<+0330>-3:30",
        "<-03>3",
        "MST7",
        "PST8PDT,J60/2,J300/2",
        /* Days counted from 0, with 29 February. (Not a rule that runs
         * past the year's end, "0/0,365/25": glibc takes the rule's year
         * from the UTC date, time.c from the local standard one, as
         * POSIX writes the rules - they differ only there.) */
        "XXX3YYY,10/0,300/23",
        "WET0WEST,M3.5.0/1,M10.5.0",
        "NPT-5:45",
        "<-0230>2:30<-0130>,M3.5.0/-2,M10.5.0/-1",
        "AAA-1:02:03BBB-2:04:05,M4.1.0/1:30:30,M9.5.6/22:15",
    };
    for (size_t i = 0; i < sizeof zones / sizeof zones[0]; i++)
        zone(zones[i]);
    if (failures) {
        printf("time: %ld of %ld checks differ from the host's\n", failures, checks);
        return 1;
    }
    printf("time: %ld checks of %zu time zones, all the same as the host's\n", checks, sizeof zones / sizeof zones[0]);
    return 0;
}
