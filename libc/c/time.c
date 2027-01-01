/* time.c - calendar time from seconds and back: gmtime, localtime,
 * mktime, difftime; and as text: strftime, asctime, ctime.
 *
 * time() itself is in the Rust half (libc/src/system.rs): seconds since
 * 1970 from the kernel's clock, which the machine's real-time clock set
 * at boot. localtime and mktime are in the time zone TZ says (J103: the
 * zone's section, below). */

#include <errno.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/timeb.h>
#include <time.h>
#include <unistd.h>

/* The civil date of day `days` after 1 January 1970 - the proleptic
 * Gregorian calendar, by Howard Hinnant's method: count in "eras" of
 * 400 years (each exactly 146097 days), and start each year on 1 March,
 * so that February, with its leap day, comes last. */
static void civil(long long days, int *year, int *month, int *day)
{
    days += 719468; /* from 1 March of year 0 */
    long long era = (days >= 0 ? days : days - 146096) / 146097;
    long long of_era = days - era * 146097;                                         /* 0 to 146096 */
    long long year_of_era = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146096) / 365; /* 0 to 399 */
    long long day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100); /* 0 to 365 */
    long long shifted_month = (5 * day_of_year + 2) / 153;                          /* 0 = March */
    *day = (int)(day_of_year - (153 * shifted_month + 2) / 5 + 1);
    *month = (int)(shifted_month < 10 ? shifted_month + 3 : shifted_month - 9); /* 1 to 12 */
    *year = (int)(year_of_era + era * 400 + (*month <= 2));
}

static int leap(int year)
{
    return (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
}

struct tm *gmtime_r(const time_t *when, struct tm *out)
{
    long long seconds = *when;
    long long days = seconds / 86400;
    long long rest = seconds % 86400;
    if (rest < 0) {
        rest += 86400;
        days--;
    }
    /* A year whose tm_year (year - 1900) would not fit an int: about
     * 2^31 years either way of 1970, 365.2425 days each. Kept a little
     * inside, so civil's int year and the subtraction cannot overflow
     * (libcgaps-1's review). */
    if (days > 784350000000L || days < -784350000000L) {
        errno = EOVERFLOW;
        return NULL;
    }
    int year, month, day;
    civil(days, &year, &month, &day);
    static const short before[12] = {0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334};
    out->tm_sec = (int)(rest % 60);
    out->tm_min = (int)(rest / 60 % 60);
    out->tm_hour = (int)(rest / 3600);
    out->tm_mday = day;
    out->tm_mon = month - 1;
    out->tm_year = year - 1900;
    /* 1 January 1970 was a Thursday (4). */
    out->tm_wday = (int)(((days % 7) + 11) % 7);
    out->tm_yday = before[month - 1] + day - 1 + (month > 2 && leap(year));
    out->tm_isdst = 0;
    return out;
}

struct tm *gmtime(const time_t *when)
{
    static struct tm kept;
    return gmtime_r(when, &kept);
}

/* ---- back from the calendar ---- */

/* Days from 1 January 1970 to the given date: civil() undone. */
static long long days_from_civil(long long year, int month, int day)
{
    year -= month <= 2;
    long long era = (year >= 0 ? year : year - 399) / 400;
    long long year_of_era = year - era * 400;                                           /* 0 to 399 */
    long long day_of_year = (153 * (month > 2 ? month - 3 : month + 9) + 2) / 5 + day - 1; /* 0 to 365 */
    long long day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    return era * 146097 + day_of_era - 719468;
}

/* ---- the time zone (J103) ----
 *
 * TZ, as POSIX says it is written: a standard time's name and how far
 * WEST of UTC it is, then - if there is one - daylight saving time's
 * name, its offset (an hour less, if not given), and when it starts and
 * ends each year:
 *
 *   IST-5:30                     India: 5 h 30 min east, all year
 *   EST5EDT,M3.2.0,M11.1.0       New York: from the 2nd Sunday of March
 *                                to the 1st Sunday of November, at 2:00
 *   <+0330>-3:30                 a name in <>, digits and signs allowed
 *   AEST-10AEDT,M10.1.0,M4.1.0/3 Sydney: summer across the new year
 *
 * A day is Mm.w.d (month, week 1-5 - 5 the last - and weekday, Sunday
 * 0), Jn (1-365, 29 February never counted) or n (0-365, counted); each
 * with /time, local, 2:00 if not said. Daylight saving time with no
 * rules has America's (M3.2.0,M11.1.0), as glibc gives it.
 *
 * No TZ, or an empty one, is UTC. A TZ that is not in this form - a
 * zone's name, ":Asia/Kolkata" - is a zone file (below).
 *
 * Offsets here are seconds EAST of UTC (local = UTC + east), the other
 * way round from TZ's. The zone is read again whenever TZ has changed,
 * under a lock of its own; struct tm has no tm_gmtoff or tm_zone (it
 * keeps the layout everything here was built with), so %z and %Z read
 * the tm's time in the zone again, as mktime does. */

#define ZONE_NAME 16

struct rule {
    char kind; /* 'M', 'J' or 'D' (the day counted from 0) */
    int month, week, day;
    long time; /* seconds after local midnight; may be negative */
};

struct zone {
    char std_name[ZONE_NAME], dst_name[ZONE_NAME];
    long std_east, dst_east;
    int has_dst;
    struct rule start, end;
};

/* A name: three or more letters, or anything but '>' between < and >. */
static const char *zone_name(const char *at, char *name)
{
    size_t n = 0;
    if (*at == '<') {
        at++;
        while (*at && *at != '>') {
            if (!((*at >= 'A' && *at <= 'Z') || (*at >= 'a' && *at <= 'z') || (*at >= '0' && *at <= '9') || *at == '+' || *at == '-'))
                return NULL;
            if (n + 1 >= ZONE_NAME)
                return NULL;
            name[n++] = *at++;
        }
        if (*at != '>')
            return NULL;
        at++;
    } else {
        while ((*at >= 'A' && *at <= 'Z') || (*at >= 'a' && *at <= 'z')) {
            if (n + 1 >= ZONE_NAME)
                return NULL;
            name[n++] = *at++;
        }
    }
    if (n < 3)
        return NULL;
    name[n] = '\0';
    return at;
}

/* [+-]hh[:mm[:ss]], hh at most `most`: seconds, signed as written. */
static const char *zone_seconds(const char *at, long most, long *out)
{
    int negative = 0;
    if (*at == '+' || *at == '-')
        negative = *at++ == '-';
    if (!(*at >= '0' && *at <= '9'))
        return NULL;
    long hours = 0;
    while (*at >= '0' && *at <= '9') {
        hours = hours * 10 + (*at++ - '0');
        if (hours > most)
            return NULL;
    }
    long seconds = hours * 3600;
    for (long unit = 60; unit >= 1 && *at == ':'; unit /= 60) {
        at++;
        if (!(at[0] >= '0' && at[0] <= '9'))
            return NULL;
        long part = at[0] - '0';
        at++;
        if (*at >= '0' && *at <= '9')
            part = part * 10 + (*at++ - '0');
        if (part > 59)
            return NULL;
        seconds += part * unit;
    }
    *out = negative ? -seconds : seconds;
    return at;
}

static const char *zone_number(const char *at, int least, int most, int *out)
{
    if (!(*at >= '0' && *at <= '9'))
        return NULL;
    int value = 0;
    while (*at >= '0' && *at <= '9') {
        value = value * 10 + (*at++ - '0');
        if (value > most)
            return NULL;
    }
    if (value < least)
        return NULL;
    *out = value;
    return at;
}

/* ,start[/time] or ,end[/time]. */
static const char *zone_rule(const char *at, struct rule *rule)
{
    if (*at++ != ',')
        return NULL;
    if (*at == 'M') {
        rule->kind = 'M';
        if (!(at = zone_number(at + 1, 1, 12, &rule->month)) || *at++ != '.' || !(at = zone_number(at, 1, 5, &rule->week)) ||
            *at++ != '.' || !(at = zone_number(at, 0, 6, &rule->day)))
            return NULL;
    } else if (*at == 'J') {
        rule->kind = 'J';
        if (!(at = zone_number(at + 1, 1, 365, &rule->day)))
            return NULL;
    } else {
        rule->kind = 'D';
        if (!(at = zone_number(at, 0, 365, &rule->day)))
            return NULL;
    }
    rule->time = 2 * 3600;
    if (*at == '/' && !(at = zone_seconds(at + 1, 167, &rule->time)))
        return NULL;
    return at;
}

/* `text` as a zone; 0 if it is not one, and *zone is then UTC. */
static int zone_parse(const char *text, struct zone *zone)
{
    struct zone z = {"UTC", "UTC", 0, 0, 0, {'M', 3, 2, 0, 7200}, {'M', 11, 1, 0, 7200}};
    *zone = z;
    if (text == NULL || *text == '\0')
        return 1;
    const char *at = zone_name(text, z.std_name);
    long west;
    if (!at || !(at = zone_seconds(at, 24, &west)))
        return 0;
    z.std_east = -west;
    z.dst_east = z.std_east + 3600;
    if (*at != '\0') {
        if (!(at = zone_name(at, z.dst_name)))
            return 0;
        z.has_dst = 1;
        if (*at != '\0' && *at != ',') {
            if (!(at = zone_seconds(at, 24, &west)))
                return 0;
            z.dst_east = -west;
        }
        if (*at == ',' && (!(at = zone_rule(at, &z.start)) || !(at = zone_rule(at, &z.end))))
            return 0;
        if (*at != '\0')
            return 0;
    } else {
        memcpy(z.dst_name, z.std_name, sizeof z.dst_name);
    }
    *zone = z;
    return 1;
}

/* ---- zone files (J103's second part) ----
 *
 * A TZ that is not a POSIX string - "Asia/Kolkata", ":Europe/Paris", or
 * a path from the root - names a zone file: TZif (RFC 8536), as the tz
 * database's zic writes them, under ZONEINFO (/share/zoneinfo) unless it
 * is a path. Its transitions are every change of offset in the zone's
 * history; its footer, a POSIX string, says what comes after the last.
 * The file is read whole and checked before anything of it is used: a
 * count past what it holds, a type or name that is not there, times out
 * of order - and it is not a zone, and the zone is UTC, as for a TZ that
 * is nothing at all. Leap seconds ("right/" zones) are not counted. */
#ifndef ZONEINFO
#define ZONEINFO "/share/zoneinfo"
#endif
#define ZONE_TRANSITIONS 4096
#define ZONE_TYPES 256
#define ZONE_CHARS 512
#define ZONE_FILE (64 * 1024 + ZONE_TRANSITIONS * 18)

struct zone_type {
    long east;
    unsigned char dst, name;
};

/* The zone TZ says now, read again whenever TZ has changed - behind a
 * lock (zone_mutex, below): localtime, mktime and strftime look a time up
 * in it while they hold it. */
static struct {
    char text[256];
    int known;
    struct zone rules;  /* TZ's own, or a file's footer */
    int file;           /* the zone is a file's */
    int has_rules;      /* for a file: a footer, after the last transition */
    int count;          /* a file's transitions */
    long long at[ZONE_TRANSITIONS];
    unsigned char type_of[ZONE_TRANSITIONS];
    int types;
    struct zone_type type[ZONE_TYPES];
    char names[ZONE_CHARS];
    char std_name[ZONE_NAME], dst_name[ZONE_NAME]; /* tzname's */
} Z = {
    .rules = {"UTC", "UTC", 0, 0, 0, {'M', 3, 2, 0, 7200}, {'M', 11, 1, 0, 7200}},
    .has_rules = 1,
    .std_name = "UTC",
    .dst_name = "UTC",
};
char *tzname[2] = {Z.std_name, Z.dst_name};
long timezone = 0;
int daylight = 0;

/* libc's own mutex (threads.rs): a call any compiler can make - tcc,
 * which builds this file in the TCC test, has no __atomic builtins. */
static pthread_mutex_t zone_mutex = PTHREAD_MUTEX_INITIALIZER;

static void zone_take(void)
{
    pthread_mutex_lock(&zone_mutex);
}

static void zone_give(void)
{
    pthread_mutex_unlock(&zone_mutex);
}

/* A big-endian number of `bytes` bytes, signed. */
static long long tzif_number(const unsigned char *at, int bytes)
{
    unsigned long long value = 0;
    for (int i = 0; i < bytes; i++)
        value = value << 8 | at[i];
    if (bytes < 8 && (value >> (bytes * 8 - 1)) & 1)
        value |= ~0ull << (bytes * 8); /* the sign */
    return (long long)value;
}

/* A TZif file's `length` bytes into Z: 1, or 0 (Z's file part then not
 * to be used) if they are not one. */
static int tzif(const unsigned char *data, size_t length)
{
    if (length < 44 || memcmp(data, "TZif", 4) != 0)
        return 0;
    const unsigned char *head = data;
    int wide = data[4] >= '2';
    for (int pass = 0; pass < 1 + wide; pass++) {
        size_t isut = (size_t)tzif_number(head + 20, 4), isstd = (size_t)tzif_number(head + 24, 4);
        size_t leap = (size_t)tzif_number(head + 28, 4), times = (size_t)tzif_number(head + 32, 4);
        size_t types = (size_t)tzif_number(head + 36, 4), chars = (size_t)tzif_number(head + 40, 4);
        if (times > ZONE_TRANSITIONS || types < 1 || types > ZONE_TYPES || chars < 1 || chars > ZONE_CHARS ||
            leap > 1000 || (isut != 0 && isut != types) || (isstd != 0 && isstd != types))
            return 0;
        size_t size = pass == 0 && wide ? 4 : (wide ? 8 : 4);
        size_t body = times * size + times + types * 6 + chars + leap * (size + 4) + isstd + isut;
        if ((size_t)(head - data) + 44 + body > length)
            return 0;
        if (pass == 0 && wide) {
            head += 44 + body; /* the 32-bit data, for readers older than version 2 */
            if ((size_t)(head - data) + 44 > length || memcmp(head, "TZif", 4) != 0)
                return 0;
            continue;
        }
        const unsigned char *at = head + 44;
        for (size_t i = 0; i < times; i++, at += size) {
            Z.at[i] = tzif_number(at, (int)size);
            if (i > 0 && Z.at[i] <= Z.at[i - 1])
                return 0;
        }
        for (size_t i = 0; i < times; i++, at++) {
            if (*at >= types)
                return 0;
            Z.type_of[i] = *at;
        }
        for (size_t i = 0; i < types; i++, at += 6) {
            long east = (long)tzif_number(at, 4);
            if (at[4] > 1 || at[5] >= chars || east < -25 * 3600 || east > 26 * 3600)
                return 0;
            Z.type[i].east = east;
            Z.type[i].dst = at[4];
            Z.type[i].name = at[5];
        }
        memcpy(Z.names, at, chars);
        if (Z.names[chars - 1] != '\0')
            return 0; /* every name ends inside the names */
        at += chars + leap * (size + 4) + isstd + isut;
        Z.count = (int)times;
        Z.types = (int)types;
        /* The footer: a POSIX string between new lines, for the times
         * after the last transition. One that is not, or none, and the
         * last transition's type holds for ever. */
        Z.has_rules = 0;
        if (wide && (size_t)(at - data) < length && *at == '\n') {
            const unsigned char *end = memchr(at + 1, '\n', length - (size_t)(at + 1 - data));
            char footer[64];
            size_t n = end ? (size_t)(end - at - 1) : sizeof footer;
            if (end && n > 0 && n < sizeof footer) {
                memcpy(footer, at + 1, n);
                footer[n] = '\0';
                Z.has_rules = zone_parse(footer, &Z.rules);
            }
        }
        return 1;
    }
    return 0;
}

/* The zone file `name` into Z: 1, or 0 if there is none or it is not one. */
static int zone_file(const char *name)
{
    char path[256];
    if (name[0] == '/') {
        if (strlen(name) >= sizeof path)
            return 0;
        strcpy(path, name);
    } else {
        /* A name in the database: nothing that steps out of it. */
        if (name[0] == '\0' || strstr(name, "..") != NULL)
            return 0;
        if ((size_t)snprintf(path, sizeof path, "%s/%s", ZONEINFO, name) >= sizeof path)
            return 0;
    }
    FILE *file = fopen(path, "rb");
    if (file == NULL)
        return 0;
    static unsigned char data[ZONE_FILE];
    size_t length = fread(data, 1, sizeof data, file);
    int more = fgetc(file) != EOF;
    fclose(file);
    return !more && tzif(data, length);
}

/* Z as TZ says, if TZ has changed since it was read. With the lock. */
static void zone_refresh(void)
{
    const char *tz = getenv("TZ");
    if (tz == NULL)
        tz = "";
    if (Z.known && strcmp(tz, Z.text) == 0)
        return;
    /* UTC, unless TZ says something else that is there. */
    Z.file = 0;
    zone_parse("", &Z.rules);
    if (strlen(tz) >= sizeof Z.text) {
        Z.known = 0; /* never kept: read again next time */
    } else {
        strcpy(Z.text, tz);
        Z.known = 1;
        if (tz[0] == ':')
            Z.file = zone_file(tz + 1);
        else if (!zone_parse(tz, &Z.rules)) /* UTC again, if not */
            Z.file = zone_file(tz);
    }
    if (!Z.file)
        Z.has_rules = 1; /* TZ's rules, or UTC's */
    /* tzname, timezone, daylight: TZ's rules; for a file, as glibc gives
     * them, its history's - the last standard time's name and offset, the
     * last daylight time's name, and whether it ever had daylight time
     * (India's IST/+0630: summer time in 1942-45). */
    const char *std = Z.rules.std_name, *dst = Z.rules.dst_name;
    long std_east = Z.rules.std_east;
    int has_dst = Z.rules.has_dst;
    if (Z.file) {
        std = dst = NULL;
        has_dst = 0;
        for (int i = Z.count - 1; i >= -1 && (std == NULL || dst == NULL); i--) {
            const struct zone_type *type = &Z.type[i >= 0 ? Z.type_of[i] : 0];
            if (type->dst && dst == NULL) {
                dst = Z.names + type->name;
                has_dst = 1;
            } else if (!type->dst && std == NULL) {
                std = Z.names + type->name;
                std_east = type->east;
            }
        }
        if (std == NULL) {
            std = Z.names + Z.type[0].name;
            std_east = Z.type[0].east;
        }
        for (int i = 0; i < Z.types && !has_dst; i++)
            has_dst = Z.type[i].dst; /* a type no transition uses */
        if (dst == NULL)
            dst = std;
    }
    snprintf(Z.std_name, sizeof Z.std_name, "%s", std);
    snprintf(Z.dst_name, sizeof Z.dst_name, "%s", dst);
    timezone = -std_east;
    daylight = has_dst;
}

void tzset(void)
{
    zone_take();
    zone_refresh();
    zone_give();
}

/* Local midnight starting the day `rule` names in `year`, as seconds
 * since 1970 counted as if local time were UTC. */
static long long rule_day(const struct rule *rule, long long year)
{
    long long first = days_from_civil(year, 1, 1);
    if (rule->kind == 'J')
        return (first + rule->day - 1 + (leap((int)year) && rule->day >= 60)) * 86400L;
    if (rule->kind == 'D')
        return (first + rule->day) * 86400L;
    static const int month_days[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    long long start = days_from_civil(year, rule->month, 1);
    int weekday = (int)(((start % 7) + 11) % 7); /* 1 January 1970 a Thursday */
    int day = 1 + (rule->day - weekday + 7) % 7 + 7 * (rule->week - 1);
    int length = month_days[rule->month - 1] + (rule->month == 2 && leap((int)year));
    while (day > length)
        day -= 7;
    return (start + day - 1) * 86400L;
}

/* Whether `when` (UTC) is in daylight saving time. The year is the one
 * standard time is in then; daylight time starts at its start time in
 * standard time, and ends at its end time in daylight time. */
static int zone_is_dst(const struct zone *zone, time_t when)
{
    if (!zone->has_dst)
        return 0;
    time_t local = when + zone->std_east;
    long long days = local / 86400 - (local % 86400 < 0);
    int year, month, day;
    civil(days, &year, &month, &day);
    long long start = rule_day(&zone->start, year) + zone->start.time - zone->std_east;
    long long end = rule_day(&zone->end, year) + zone->end.time - zone->dst_east;
    if (start < end)
        return when >= start && when < end;
    /* The southern hemisphere: daylight time across the new year. */
    return !(when >= end && when < start);
}

/* ---- local time ---- */

/* What the zone says of the instant `when`: the offset east, whether it
 * is daylight time, and the name (Z's own: used while the lock is held).
 * With the lock. */
static const char *zone_lookup(long long when, long *east, int *dst)
{
    if (Z.file && !(Z.has_rules && Z.count > 0 && when >= Z.at[Z.count - 1]) && !(Z.has_rules && Z.count == 0)) {
        /* Before the first transition, the first type (RFC 8536); after
         * one, its type - found by halving. */
        int type = 0;
        if (Z.count > 0 && when >= Z.at[0]) {
            int low = 0, high = Z.count - 1; /* at[low] <= when */
            while (low < high) {
                int middle = low + (high - low + 1) / 2;
                if (Z.at[middle] <= when)
                    low = middle;
                else
                    high = middle - 1;
            }
            type = Z.type_of[low];
        }
        *east = Z.type[type].east;
        *dst = Z.type[type].dst;
        return Z.names + Z.type[type].name;
    }
    *dst = zone_is_dst(&Z.rules, (time_t)when);
    *east = *dst ? Z.rules.dst_east : Z.rules.std_east;
    return *dst ? Z.rules.dst_name : Z.rules.std_name;
}

/* The offset of the time nearest `when` whose daylight time is `dst`, if
 * one is within NEAREST seconds: 1, and *east. With the lock. */
#define NEAREST 536454000LL
static int zone_nearest(long long when, int dst, long *east)
{
    long long best = NEAREST + 1;
    if (!Z.file || Z.has_rules) {
        /* The rules: the whole year has both, if it has daylight time;
         * for a file, from its last transition on. */
        long long from = Z.file && Z.count > 0 ? Z.at[Z.count - 1] : -(1LL << 62);
        if (dst ? Z.rules.has_dst : 1) {
            long long distance = when >= from ? 0 : from - when;
            if (distance < best) {
                best = distance;
                *east = dst ? Z.rules.dst_east : Z.rules.std_east;
            }
        }
    }
    if (Z.file) {
        /* Before the first transition: type 0. */
        if (Z.type[0].dst == dst) {
            long long distance = Z.count == 0 || when < Z.at[0] ? 0 : when - Z.at[0];
            if (distance < best) {
                best = distance;
                *east = Z.type[0].east;
            }
        }
        /* Each transition's type, from it to the next. */
        for (int i = 0; i < Z.count; i++) {
            const struct zone_type *type = &Z.type[Z.type_of[i]];
            if (type->dst != dst)
                continue;
            long long start = Z.at[i], end = i + 1 < Z.count ? Z.at[i + 1] : (1LL << 62);
            long long distance = when < start ? start - when : when >= end ? when - end + 1 : 0;
            if (distance < best) {
                best = distance;
                *east = type->east;
            }
        }
    }
    return best <= NEAREST;
}

/* The instant a local time is - `local` its seconds counted as if it were
 * UTC, `want` its tm_isdst - with that instant's offset, daylight time and
 * name. With the lock.
 *
 * The offsets in force a day before and after are the ones it can be
 * read with (no zone changes offset twice in a day); a reading fits if
 * the instant it gives has that offset. As glibc:
 *   - tm_isdst -1: a reading that fits - of two (the hour that happens
 *     twice, clocks going back), the earlier instant; of none (the hour
 *     that never happens, clocks going forward), the offset before, so
 *     2:30 is read in standard time and comes out as 3:30 daylight time;
 *   - tm_isdst 0 or 1: a reading that fits and is that; if none is (a
 *     summer time said to be standard), the offset that would be: the
 *     zone's daylight or standard offset, or an hour from the one there
 *     is. */
static long long zone_reading(long long local, int want, long *east, int *dst, const char **name)
{
    long offset[3];
    int daylight_time[3];
    for (int i = 0; i < 3; i++)
        zone_lookup(local + (i - 1) * 86400LL, &offset[i], &daylight_time[i]);
    long long chosen = 0;
    int found = 0;
    for (int i = 0; i < 3; i++) {
        long long when = local - offset[i];
        long e;
        int d;
        zone_lookup(when, &e, &d);
        if (e != offset[i] || d != daylight_time[i])
            continue; /* does not fit */
        if (want >= 0 && d != (want > 0))
            continue;
        if (!found || when < chosen) {
            chosen = when;
            found = 1;
        }
    }
    if (!found && want < 0) {
        chosen = local - offset[0]; /* the hour that never happens */
    } else if (!found) {
        /* tm_isdst says what the time is not: read it so all the same,
         * with the offset of the nearest time that is (as glibc, which
         * looks about 17 years either way); none, and an hour from the
         * offset there is. */
        long other = 0;
        if (!zone_nearest(local - offset[1], want > 0, &other))
            other = offset[1] + (want > 0 ? 3600 : -3600);
        chosen = local - other;
    }
    *name = zone_lookup(chosen, east, dst);
    return chosen;
}

struct tm *localtime_r(const time_t *when, struct tm *out)
{
    long east;
    int dst;
    zone_take();
    zone_refresh();
    zone_lookup(*when, &east, &dst);
    zone_give();
    time_t local = *when + east;
    if (gmtime_r(&local, out) == NULL)
        return NULL;
    out->tm_isdst = dst;
    return out;
}

struct tm *localtime(const time_t *when)
{
    static struct tm kept;
    return localtime_r(when, &kept);
}

/* A broken-down time's seconds, counted as if it were UTC: months out of
 * range first, carried into years; then the rest is only seconds, which
 * may be any number. */
static long long local_seconds(const struct tm *t)
{
    long long month = t->tm_mon;
    long long year = t->tm_year + 1900L + month / 12;
    month %= 12;
    if (month < 0) {
        month += 12;
        year--;
    }
    long long days = days_from_civil(year, (int)month + 1, 1) + t->tm_mday - 1;
    return days * 86400LL + t->tm_hour * 3600LL + t->tm_min * 60LL + t->tm_sec;
}

time_t mktime(struct tm *t)
{
    long long local = local_seconds(t);
    long east;
    int dst;
    const char *name;
    zone_take();
    zone_refresh();
    time_t when = (time_t)zone_reading(local, t->tm_isdst, &east, &dst, &name);
    zone_give();
    time_t shown = when + east;
    struct tm out;
    if (gmtime_r(&shown, &out) == NULL)
        return (time_t)-1;
    *t = out;
    t->tm_isdst = dst;
    return when;
}

/* mktime with no zone (not POSIX until 2024, but in every libc): the
 * same seconds, read as UTC, and the fields put right by gmtime_r. */
time_t timegm(struct tm *t)
{
    time_t when = (time_t)local_seconds(t);
    struct tm out;
    if (gmtime_r(&when, &out) == NULL)
        return (time_t)-1;
    *t = out;
    return when;
}

double difftime(time_t end, time_t start)
{
    return (double)(end - start);
}

/* ---- the calendar as text ---- */

static const char *const day_names[7] = {
    "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
};
static const char *const month_names[12] = {
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
};

/* The ISO 8601 week-numbering year and week (%G, %V): weeks start on
 * Monday, and week 1 is the one with the year's first Thursday in it.
 * So 1 January can be in week 52 or 53 of the year before, and 31
 * December in week 1 of the next. */
static void iso_week(const struct tm *t, int *iso_year, int *week)
{
    int year = t->tm_year + 1900;
    int weekday = (t->tm_wday + 6) % 7; /* Monday 0 */
    /* The Thursday of this week: its year is the ISO year. */
    int thursday = t->tm_yday - weekday + 3;
    int days_in_year = leap(year) ? 366 : 365;
    if (thursday < 0) {
        year--;
        thursday += leap(year) ? 366 : 365;
    } else if (thursday >= days_in_year) {
        thursday -= days_in_year;
        year++;
    }
    *iso_year = year;
    *week = thursday / 7 + 1;
}

size_t strftime(char *to, size_t size, const char *format, const struct tm *t)
{
    size_t n = 0;
    char piece[64];
    for (const char *f = format; *f; f++) {
        const char *text = piece;
        if (*f != '%') {
            piece[0] = *f;
            piece[1] = '\0';
        } else {
            f++;
            /* E and O ask for a locale's other era or digits; "C" has
             * none, so they change nothing. */
            if (*f == 'E' || *f == 'O')
                f++;
            int hour12 = t->tm_hour % 12 == 0 ? 12 : t->tm_hour % 12;
            int iso_year, week;
            switch (*f) {
            case 'a': snprintf(piece, sizeof piece, "%.3s", day_names[t->tm_wday % 7]); break;
            case 'A': text = day_names[t->tm_wday % 7]; break;
            case 'b': case 'h': snprintf(piece, sizeof piece, "%.3s", month_names[t->tm_mon % 12]); break;
            case 'B': text = month_names[t->tm_mon % 12]; break;
            case 'c':
                snprintf(piece, sizeof piece, "%.3s %.3s %2d %02d:%02d:%02d %d", day_names[t->tm_wday % 7],
                         month_names[t->tm_mon % 12], t->tm_mday, t->tm_hour, t->tm_min, t->tm_sec,
                         t->tm_year + 1900);
                break;
            case 'C': snprintf(piece, sizeof piece, "%02d", (t->tm_year + 1900) / 100); break;
            case 'd': snprintf(piece, sizeof piece, "%02d", t->tm_mday); break;
            case 'D': case 'x':
                snprintf(piece, sizeof piece, "%02d/%02d/%02d", t->tm_mon + 1, t->tm_mday, (t->tm_year + 1900) % 100);
                break;
            case 'e': snprintf(piece, sizeof piece, "%2d", t->tm_mday); break;
            case 'F': snprintf(piece, sizeof piece, "%d-%02d-%02d", t->tm_year + 1900, t->tm_mon + 1, t->tm_mday); break;
            case 'g': iso_week(t, &iso_year, &week); snprintf(piece, sizeof piece, "%02d", iso_year % 100); break;
            case 'G': iso_week(t, &iso_year, &week); snprintf(piece, sizeof piece, "%d", iso_year); break;
            case 'H': snprintf(piece, sizeof piece, "%02d", t->tm_hour); break;
            case 'I': snprintf(piece, sizeof piece, "%02d", hour12); break;
            case 'j': snprintf(piece, sizeof piece, "%03d", t->tm_yday + 1); break;
            case 'm': snprintf(piece, sizeof piece, "%02d", t->tm_mon + 1); break;
            case 'M': snprintf(piece, sizeof piece, "%02d", t->tm_min); break;
            case 'n': text = "\n"; break;
            case 'p': text = t->tm_hour < 12 ? "AM" : "PM"; break;
            case 'r':
                snprintf(piece, sizeof piece, "%02d:%02d:%02d %s", hour12, t->tm_min, t->tm_sec, t->tm_hour < 12 ? "AM" : "PM");
                break;
            case 'R': snprintf(piece, sizeof piece, "%02d:%02d", t->tm_hour, t->tm_min); break;
            case 'S': snprintf(piece, sizeof piece, "%02d", t->tm_sec); break;
            /* Seconds since the epoch (a GNU and BSD extension, in POSIX
             * 2024): the time `t` names as local time, as mktime reads
             * it - on a copy, `t` being const (netsurf-1: NetSurf's
             * utils/time.c writes times so). */
            case 's': {
                struct tm copy = *t;
                snprintf(piece, sizeof piece, "%lld", (long long)mktime(&copy));
                break;
            }
            case 't': text = "\t"; break;
            case 'T': case 'X': snprintf(piece, sizeof piece, "%02d:%02d:%02d", t->tm_hour, t->tm_min, t->tm_sec); break;
            case 'u': snprintf(piece, sizeof piece, "%d", t->tm_wday == 0 ? 7 : t->tm_wday); break;
            /* Weeks starting on Sunday (U) or Monday (W); days before
             * the first such day are week 0. */
            case 'U': snprintf(piece, sizeof piece, "%02d", (t->tm_yday + 7 - t->tm_wday) / 7); break;
            case 'V': iso_week(t, &iso_year, &week); snprintf(piece, sizeof piece, "%02d", week); break;
            case 'w': snprintf(piece, sizeof piece, "%d", t->tm_wday); break;
            case 'W': snprintf(piece, sizeof piece, "%02d", (t->tm_yday + 7 - (t->tm_wday + 6) % 7) / 7); break;
            case 'y': snprintf(piece, sizeof piece, "%02d", (t->tm_year + 1900) % 100); break;
            case 'Y': snprintf(piece, sizeof piece, "%d", t->tm_year + 1900); break;
            case 'z':
            case 'Z': {
                /* The offset, +hhmm east, or the name, of the instant the
                 * tm is in the zone - read as mktime reads it. With
                 * tm_isdst negative no zone can be told (POSIX: "no
                 * characters"; glibc's %z and musl's both give none), as
                 * GLib's g_date_strftime relies on. */
                if (t->tm_isdst < 0) {
                    text = "";
                    break;
                }
                long east;
                int dst;
                const char *name;
                zone_take();
                zone_refresh();
                zone_reading(local_seconds(t), t->tm_isdst, &east, &dst, &name);
                if (*f == 'Z')
                    snprintf(piece, sizeof piece, "%s", name);
                zone_give();
                if (*f == 'z') {
                    long size = east < 0 ? -east : east;
                    snprintf(piece, sizeof piece, "%c%02ld%02ld", east < 0 ? '-' : '+', size / 3600, size / 60 % 60);
                }
                break;
            }
            case '%': text = "%"; break;
            case '\0': f--; text = ""; break; /* a % at the very end */
            default: /* not a conversion: written as it is */
                snprintf(piece, sizeof piece, "%%%c", *f);
                break;
            }
        }
        size_t length = strlen(text);
        if (n + length >= size)
            return 0;
        memcpy(to + n, text, length);
        n += length;
    }
    if (size == 0)
        return 0;
    to[n] = '\0';
    return n;
}

char *asctime(const struct tm *t)
{
    static char text[32];
    if (strftime(text, sizeof text, "%c\n", t) == 0)
        text[0] = '\0';
    return text;
}

char *ctime(const time_t *when)
{
    return asctime(localtime(when));
}


/* ---- ftime (sys/timeb.h) ---- */

/* The time of day to the millisecond, cut (not rounded) from
 * clock_gettime's nanoseconds, so it never runs ahead of time(). No
 * zone: glibc's gives 0 and 0 too - localtime is the way to it. */
int ftime(struct timeb *tp)
{
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    tp->time = now.tv_sec;
    tp->millitm = (unsigned short)(now.tv_nsec / 1000000);
    tp->timezone = 0;
    tp->dstflag = 0;
    return 0;
}


/* ---- sleep (unistd.h) ---- */

unsigned sleep(unsigned seconds)
{
    struct timespec wanted = { .tv_sec = (time_t)seconds, .tv_nsec = 0 }, left = { 0, 0 };
    if (nanosleep(&wanted, &left) == 0)
        return 0;
    /* Cut short: what is left, a part of a second counted as one. */
    return (unsigned)left.tv_sec + (left.tv_nsec > 0 ? 1u : 0u);
}
