/* getdate.c - getdate (POSIX, XSI; time.h): a date written by a user,
 * read by the strptime templates in the file DATEMSK names, one a line,
 * the first that reads the whole text winning. The fields the text did
 * not give are filled in as POSIX says, from the local time now: a
 * weekday alone is that day from today on; a month without a year is
 * that month from this one on, its first day if no day is given; with
 * no date at all, an hour is that hour from this one on (today or
 * tomorrow); with no hour, minute and second, the time now; a time with
 * some of them gives 0 for the others. The result, made whole by
 * mktime, is in static storage the next call overwrites. NULL and
 * getdate_err on failure: 1 no DATEMSK, 2 its file cannot be opened,
 * 3 its status cannot be read, 4 it is no regular file, 5 it could not
 * be read, 6 no memory, 7 no template matched, 8 the date is not one
 * (mktime could not make it). TheTaaJ's strptime knows no %Z. */

/* For getdate's own declarations (time.h gives them only when asked). */
#define _XOPEN_SOURCE 700
#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>

int getdate_err;

#define UNSET INT_MIN

struct tm *getdate(const char *text)
{
    static struct tm result;
    const char *templates = getenv("DATEMSK");
    if (templates == NULL || templates[0] == '\0') {
        getdate_err = 1;
        return NULL;
    }
    FILE *file = fopen(templates, "re");
    if (file == NULL) {
        getdate_err = errno == ENOMEM ? 6 : 2;
        return NULL;
    }
    struct stat status;
    if (fstat(fileno(file), &status) != 0) {
        fclose(file);
        getdate_err = 3;
        return NULL;
    }
    if (!S_ISREG(status.st_mode)) {
        fclose(file);
        getdate_err = 4;
        return NULL;
    }
    char line[1024];
    struct tm got;
    int found = 0;
    while (fgets(line, sizeof line, file) != NULL) {
        size_t length = strcspn(line, "\n");
        if (line[length] != '\n' && !feof(file)) {
            /* A line that filled the buffer (1023 bytes with no new
             * line read, even a last line of exactly that): not read
             * in pieces - skipped whole. */
            int c;
            while ((c = getc(file)) != EOF && c != '\n')
                ;
            continue;
        }
        line[length] = '\0';
        memset(&got, 0, sizeof got);
        got.tm_sec = got.tm_min = got.tm_hour = got.tm_mday = got.tm_mon = got.tm_year = UNSET;
        got.tm_wday = got.tm_yday = UNSET;
        const char *end = strptime(text, line, &got);
        if (end != NULL && *end == '\0') {
            /* %p with no hour in the template turns strptime's unset
             * hour into a number (musl's tm_hour %= 12): read again
             * from another unset hour, and an hour that differs was
             * never given. */
            struct tm again;
            memset(&again, 0, sizeof again);
            again.tm_sec = again.tm_min = again.tm_mday = again.tm_mon = again.tm_year = UNSET;
            again.tm_wday = again.tm_yday = UNSET;
            again.tm_hour = UNSET + 5;
            if (strptime(text, line, &again) == NULL || again.tm_hour != got.tm_hour)
                got.tm_hour = UNSET;
            found = 1;
            break;
        }
    }
    int read_error = ferror(file);
    fclose(file);
    if (!found) {
        getdate_err = read_error ? 5 : 7;
        return NULL;
    }

    time_t now = time(NULL);
    struct tm today;
    if (localtime_r(&now, &today) == NULL) {
        getdate_err = 8;
        return NULL;
    }
    struct tm t = today;
    t.tm_isdst = -1;
    /* The time: the one given, 0 for its missing parts; none given, now. */
    if (got.tm_hour != UNSET || got.tm_min != UNSET || got.tm_sec != UNSET) {
        t.tm_hour = got.tm_hour != UNSET ? got.tm_hour : 0;
        t.tm_min = got.tm_min != UNSET ? got.tm_min : 0;
        t.tm_sec = got.tm_sec != UNSET ? got.tm_sec : 0;
    }
    int has_date = got.tm_year != UNSET || got.tm_mon != UNSET || got.tm_mday != UNSET || got.tm_yday != UNSET;
    if (!has_date && got.tm_wday != UNSET) {
        /* A weekday alone: from today on. */
        t.tm_mday += (got.tm_wday - today.tm_wday + 7) % 7;
    } else if (!has_date) {
        /* No date: an hour before this one is tomorrow's. */
        if (got.tm_hour != UNSET && got.tm_hour < today.tm_hour)
            t.tm_mday++;
    } else if (got.tm_year == UNSET && got.tm_mon != UNSET) {
        /* A month without a year: from this month on. */
        if (got.tm_mon < today.tm_mon)
            t.tm_year++;
        t.tm_mon = got.tm_mon;
        t.tm_mday = got.tm_mday != UNSET ? got.tm_mday : 1;
    } else if (got.tm_year != UNSET) {
        t.tm_year = got.tm_year;
        if (got.tm_mon == UNSET && got.tm_mday == UNSET && got.tm_yday != UNSET) {
            t.tm_mon = 0;
            t.tm_mday = got.tm_yday + 1; /* the day of the year: mktime places it */
        } else {
            t.tm_mon = got.tm_mon != UNSET ? got.tm_mon : 0;
            t.tm_mday = got.tm_mday != UNSET ? got.tm_mday : 1;
        }
    } else if (got.tm_mday != UNSET) {
        /* A day of the month alone: this month's. */
        t.tm_mday = got.tm_mday;
    } else {
        /* A day of the year alone: this year's. */
        t.tm_mon = 0;
        t.tm_mday = got.tm_yday + 1;
    }
    /* A day the month does not have ("Feb 31"): not a date, not one
     * mktime may move into the next month (POSIX's 8, as glibc's). */
    if (got.tm_mday != UNSET) {
        static const int days[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
        long year = (long)t.tm_year + 1900 + (t.tm_mon >= 0 ? t.tm_mon / 12 : (t.tm_mon - 11) / 12);
        int month = ((t.tm_mon % 12) + 12) % 12;
        int most = days[month] + (month == 1 && year % 4 == 0 && (year % 100 != 0 || year % 400 == 0));
        if (t.tm_mday < 1 || t.tm_mday > most) {
            getdate_err = 8;
            return NULL;
        }
    }
    errno = 0;
    if (mktime(&t) == (time_t)-1 && errno != 0) {
        getdate_err = 8;
        return NULL;
    }
    result = t;
    return &result;
}
