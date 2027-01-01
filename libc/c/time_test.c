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
#include <unistd.h>

struct tm *taaj_localtime_r(const time_t *when, struct tm *out);
time_t taaj_mktime(struct tm *t);
time_t taaj_timegm(struct tm *t);
void taaj_tzset(void);
size_t taaj_strftime(char *to, size_t size, const char *format, const struct tm *t);
extern char *taaj_tzname[2];
extern long taaj_timezone;
extern int taaj_daylight;
/* sys/timeb.h's struct (time.c's ftime), named apart from the host's. */
struct taaj_timeb {
    time_t time;
    unsigned short millitm;
    short timezone;
    short dstflag;
};
int taaj_ftime(struct taaj_timeb *tp);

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

/* `against` 0 leaves out mktime with tm_isdst against the date, for a
 * zone file: glibc then takes the offset of the first time with that
 * tm_isdst its search meets, stepping out a week at a time; time.c the
 * nearest. POSIX leaves it open, and a TZ string's zone has the same
 * answer either way (compared). */
static void zone_between(const char *tz, time_t first, unsigned long long span, int rounds, int against)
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
    for (int round = 0; round < rounds; round++) {
        time_t when = first + (time_t)(next() % span);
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
            else if (how == 2 && !against)
                continue;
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

/* A TZ string's zone: from 1971 to 2096, past a 32-bit time_t's end
 * too. Not before 1970: glibc keeps a TZ string's daylight time rules
 * from 1970 on, and gives earlier years none; POSIX, musl and time.c keep
 * them every year. */
static void zone(const char *tz)
{
    zone_between(tz, 31536000, 4000000000ull, 20000, 1);
}

/* A zone file's: its whole history, from 1902 to 2096. */
static void zone_file(const char *tz)
{
    zone_between(tz, -2100000000, 6200000000ull, 6000, 0);
}

/* A zone file spoiled: cut short at every length, and bytes changed - it
 * must be read as a zone or as nothing (UTC), and never past its end
 * (ASan says if it is). */
static void spoiled(const char *from)
{
    FILE *in = fopen(from, "rb");
    if (in == NULL)
        return;
    static unsigned char data[1 << 16];
    size_t length = fread(data, 1, sizeof data, in);
    fclose(in);
    char path[] = "/tmp/taaj-time-test-zone-XXXXXX";
    int fd = mkstemp(path);
    if (fd < 0)
        return;
    close(fd);
    for (int round = 0; round < 400; round++) {
        unsigned char copy[1 << 16];
        size_t cut = round < 200 ? length * (size_t)round / 200 : length;
        memcpy(copy, data, cut);
        if (round >= 200)
            for (int k = 0; k < 4; k++)
                copy[next() % cut] = (unsigned char)next();
        FILE *out = fopen(path, "wb");
        fwrite(copy, 1, cut, out);
        fclose(out);
        setenv("TZ", path, 1);
        taaj_tzset();
        time_t when = (time_t)(next() % 4000000000ull);
        struct tm t;
        taaj_localtime_r(&when, &t);
        t.tm_isdst = -1;
        taaj_mktime(&t);
        checks++;
    }
    unlink(path);
}

/* timegm (libc-gaps-1) against glibc's: fields out of range both ways,
 * years 1700 to 2300, and tm_isdst anything - ignored, in any TZ (set
 * to one with daylight time, which timegm must not look at). */
static void timegm_against_host(void)
{
    setenv("TZ", "CET-1CEST,M3.5.0,M10.5.0/3", 1);
    tzset();
    taaj_tzset();
    for (int round = 0; round < 200000; round++) {
        struct tm t;
        memset(&t, 0, sizeof t);
        t.tm_year = (int)(next() % 600) - 200;
        t.tm_mon = (int)(next() % 40) - 14;
        t.tm_mday = (int)(next() % 80) - 20;
        t.tm_hour = (int)(next() % 60) - 15;
        t.tm_min = (int)(next() % 200) - 70;
        t.tm_sec = (int)(next() % 200) - 70;
        t.tm_isdst = (int)(next() % 3) - 1;
        t.tm_wday = 9;
        t.tm_yday = 999;
        struct tm o = t;
        time_t mine = taaj_timegm(&o), host = timegm(&t);
        checks++;
        if (mine != host || !same_tm(&o, &t)) {
            char what[160];
            snprintf(what, sizeof what, "timegm of %d-%d-%d %d:%d:%d: %lld, the host's %lld", t.tm_year, t.tm_mon, t.tm_mday,
                     t.tm_hour, t.tm_min, t.tm_sec, (long long)mine, (long long)host);
            fail("timegm", what);
        }
    }
    /* Years tm_year cannot hold once normalised (libcgaps-1's review):
     * -1 and the fields left, where glibc says EOVERFLOW. */
    static const int far[][2] = {{2147483647, 0}, {2147483647, 11}, {-2147483647 - 1, 0}, {2147481747, 12}};
    for (unsigned i = 0; i < sizeof far / sizeof far[0]; i++) {
        struct tm o;
        memset(&o, 0, sizeof o);
        o.tm_year = far[i][0];
        o.tm_mon = far[i][1];
        o.tm_mday = 1;
        checks++;
        if (taaj_timegm(&o) != (time_t)-1 || o.tm_year != far[i][0] || o.tm_mon != far[i][1])
            fail("timegm", "a year tm_year cannot hold: not -1, or the fields changed");
    }
    /* A far year still in range: held, and its fields right. */
    struct tm edge;
    memset(&edge, 0, sizeof edge);
    edge.tm_year = 2147000000;
    edge.tm_mday = 1;
    checks++;
    if (taaj_timegm(&edge) == (time_t)-1 || edge.tm_year != 2147000000 || edge.tm_yday != 0)
        fail("timegm", "a far year tm_year can hold: refused or wrong");
    unsetenv("TZ");
}

/* ftime (sys/timeb.h): the host's clock_gettime cut to milliseconds -
 * never ahead of a reading after it, never behind one before it by a
 * millisecond or more; no zone. */
static void ftime_against_host(void)
{
    for (int round = 0; round < 1000; round++) {
        struct timespec before, after;
        struct taaj_timeb got;
        memset(&got, 0x55, sizeof got);
        clock_gettime(CLOCK_REALTIME, &before);
        int result = taaj_ftime(&got);
        clock_gettime(CLOCK_REALTIME, &after);
        long long ms = (long long)got.time * 1000 + got.millitm;
        long long low = (long long)before.tv_sec * 1000 + before.tv_nsec / 1000000;
        long long high = (long long)after.tv_sec * 1000 + after.tv_nsec / 1000000;
        checks++;
        if (result != 0 || got.millitm > 999 || ms < low || ms > high || got.timezone != 0 || got.dstflag != 0) {
            fail("ftime", "not the host's time to the millisecond, or a zone");
            return;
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
    /* Zone files: the host's (time.c built with ZONEINFO
     * /usr/share/zoneinfo for this), with their whole history. */
    static const char *const files[] = {
        "Asia/Kolkata", "America/New_York", "Europe/London", "Europe/Paris", "Australia/Sydney", "Australia/Lord_Howe",
        "Pacific/Chatham", "Asia/Kathmandu", "America/St_Johns", "Africa/Casablanca", "Europe/Dublin", "America/Sao_Paulo",
        "Pacific/Apia", "Asia/Tehran", "America/Caracas", "Antarctica/Troll", "Europe/Moscow", "Asia/Shanghai",
        "America/Los_Angeles", "Pacific/Honolulu", "UTC", "Etc/GMT+5", "America/Santiago", "Pacific/Kiritimati",
        "America/Nuuk", ":Asia/Tokyo", "/usr/share/zoneinfo/Europe/Berlin", "Asia/Gaza",
    };
    for (size_t i = 0; i < sizeof files / sizeof files[0]; i++)
        zone_file(files[i]);
    spoiled("/usr/share/zoneinfo/America/New_York");
    spoiled("/usr/share/zoneinfo/Europe/Dublin");
    timegm_against_host();
    ftime_against_host();
    if (failures) {
        printf("time: %ld of %ld checks differ from the host's\n", failures, checks);
        return 1;
    }
    printf("time: %ld checks of %zu time zones and %zu zone files, all the same as the host's\n", checks,
           sizeof zones / sizeof zones[0], sizeof files / sizeof files[0]);
    return 0;
}
