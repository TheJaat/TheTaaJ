/* time.c - calendar time from seconds and back: gmtime, localtime,
 * mktime, difftime; and as text: strftime, asctime, ctime.
 *
 * time() itself is in the Rust half (libc/src/system.rs): seconds since
 * 1970 from the kernel's clock, which the machine's real-time clock set
 * at boot. localtime and mktime are in the time zone TZ says (J103: the
 * zone's section, below). */

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

/* The civil date of day `days` after 1 January 1970 - the proleptic
 * Gregorian calendar, by Howard Hinnant's method: count in "eras" of
 * 400 years (each exactly 146097 days), and start each year on 1 March,
 * so that February, with its leap day, comes last. */
static void civil(long days, int *year, int *month, int *day)
{
    days += 719468; /* from 1 March of year 0 */
    long era = (days >= 0 ? days : days - 146096) / 146097;
    long of_era = days - era * 146097;                                         /* 0 to 146096 */
    long year_of_era = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146096) / 365; /* 0 to 399 */
    long day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100); /* 0 to 365 */
    long shifted_month = (5 * day_of_year + 2) / 153;                          /* 0 = March */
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
    long seconds = *when;
    long days = seconds / 86400;
    long rest = seconds % 86400;
    if (rest < 0) {
        rest += 86400;
        days--;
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
static long days_from_civil(long year, int month, int day)
{
    year -= month <= 2;
    long era = (year >= 0 ? year : year - 399) / 400;
    long year_of_era = year - era * 400;                                           /* 0 to 399 */
    long day_of_year = (153 * (month > 2 ? month - 3 : month + 9) + 2) / 5 + day - 1; /* 0 to 365 */
    long day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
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
 * zone's name, ":Asia/Kolkata" - is UTC too: the zone files are J103's
 * second part.
 *
 * Offsets here are seconds EAST of UTC (local = UTC + east), the other
 * way round from TZ's. The zone is read again whenever TZ has changed,
 * under a lock of its own; struct tm has no tm_gmtoff or tm_zone (it
 * keeps the layout everything here was built with), so %z and %Z say
 * the zone's offset and name for the tm's tm_isdst. */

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

/* The zone TZ says now: parsed again only when TZ has changed. The lock
 * is libc's own mutex (threads.rs): a call any compiler can make - tcc,
 * which builds this file in the TCC test, has no __atomic builtins. */
static pthread_mutex_t zone_mutex = PTHREAD_MUTEX_INITIALIZER;
static char zone_text[256];
static int zone_known;
static struct zone zone_now = {"UTC", "UTC", 0, 0, 0, {'M', 3, 2, 0, 7200}, {'M', 11, 1, 0, 7200}};
char *tzname[2] = {zone_now.std_name, zone_now.dst_name};
long timezone = 0;
int daylight = 0;

static void zone_current(struct zone *out)
{
    pthread_mutex_lock(&zone_mutex);
    const char *tz = getenv("TZ");
    if (tz == NULL)
        tz = "";
    if (!zone_known || strncmp(tz, zone_text, sizeof zone_text) != 0) {
        if (strlen(tz) >= sizeof zone_text || !zone_parse(tz, &zone_now))
            zone_parse("", &zone_now);
        strncpy(zone_text, tz, sizeof zone_text - 1);
        zone_known = 1;
        timezone = -zone_now.std_east;
        daylight = zone_now.has_dst;
    }
    *out = zone_now;
    pthread_mutex_unlock(&zone_mutex);
}

void tzset(void)
{
    struct zone zone;
    zone_current(&zone);
}

/* Local midnight starting the day `rule` names in `year`, as seconds
 * since 1970 counted as if local time were UTC. */
static long rule_day(const struct rule *rule, long year)
{
    long first = days_from_civil(year, 1, 1);
    if (rule->kind == 'J')
        return (first + rule->day - 1 + (leap((int)year) && rule->day >= 60)) * 86400L;
    if (rule->kind == 'D')
        return (first + rule->day) * 86400L;
    static const int month_days[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    long start = days_from_civil(year, rule->month, 1);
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
    long days = local / 86400 - (local % 86400 < 0);
    int year, month, day;
    civil(days, &year, &month, &day);
    long start = rule_day(&zone->start, year) + zone->start.time - zone->std_east;
    long end = rule_day(&zone->end, year) + zone->end.time - zone->dst_east;
    if (start < end)
        return when >= start && when < end;
    /* The southern hemisphere: daylight time across the new year. */
    return !(when >= end && when < start);
}

/* ---- local time ---- */

struct tm *localtime_r(const time_t *when, struct tm *out)
{
    struct zone zone;
    zone_current(&zone);
    int dst = zone_is_dst(&zone, *when);
    time_t local = *when + (dst ? zone.dst_east : zone.std_east);
    gmtime_r(&local, out);
    out->tm_isdst = dst;
    return out;
}

struct tm *localtime(const time_t *when)
{
    static struct tm kept;
    return localtime_r(when, &kept);
}

time_t mktime(struct tm *t)
{
    /* Months out of range first, carrying into years; then everything
     * else is just seconds, which may be any number: the local time, as
     * if it were UTC. */
    long month = t->tm_mon;
    long year = t->tm_year + 1900L + month / 12;
    month %= 12;
    if (month < 0) {
        month += 12;
        year--;
    }
    long days = days_from_civil(year, (int)month + 1, 1) + t->tm_mday - 1;
    time_t local = days * 86400 + t->tm_hour * 3600L + t->tm_min * 60L + t->tm_sec;

    /* Which offset. As glibc: the one tm_isdst says, if it says - an
     * hour more than standard time's for 1, even in a zone with no
     * daylight time (it is how a program says "this was summer time").
     * If not (-1), the one under which the time is what it says; in the
     * hour that never happens (clocks going forward), standard time's;
     * in the hour that happens twice (going back), the first, daylight
     * time's - POSIX leaves both to the library. */
    struct zone zone;
    zone_current(&zone);
    time_t as_std = local - zone.std_east, as_dst = local - zone.dst_east;
    time_t when;
    if (t->tm_isdst > 0) {
        when = as_dst;
    } else if (t->tm_isdst == 0 || !zone.has_dst) {
        when = as_std;
    } else {
        /* Read as daylight time, is it daylight time? Then it is - or
         * it is the hour that happens twice, and this the first. If not,
         * standard time: the time is, or it is the hour that never is. */
        when = zone_is_dst(&zone, as_dst) ? as_dst : as_std;
    }
    localtime_r(&when, t);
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
            case 'z': {
                /* The zone's offset for the tm's tm_isdst: +hhmm east. */
                struct zone zone;
                zone_current(&zone);
                long east = t->tm_isdst > 0 && zone.has_dst ? zone.dst_east : zone.std_east;
                long size = east < 0 ? -east : east;
                snprintf(piece, sizeof piece, "%c%02ld%02ld", east < 0 ? '-' : '+', size / 3600, size / 60 % 60);
                break;
            }
            case 'Z': {
                struct zone zone;
                zone_current(&zone);
                snprintf(piece, sizeof piece, "%s", t->tm_isdst > 0 && zone.has_dst ? zone.dst_name : zone.std_name);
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

