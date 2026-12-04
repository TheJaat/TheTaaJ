/* syslog.c - syslog.h's functions (J86): a line, formatted as printf
 * does, with %m for strerror(errno), written to the system log through
 * __taaj_log (the Rust half's lib.rs) - one write, so lines of two
 * threads never mix. */

#include <errno.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <syslog.h>
#include <unistd.h>

int __taaj_log(const char *bytes, size_t count);

/* What openlog set: kept for every thread, behind a lock. */
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static const char *log_ident;
static int log_options;
static int log_mask = 0xff;

void openlog(const char *ident, int options, int facility)
{
    (void)facility;
    pthread_mutex_lock(&lock);
    log_ident = ident;
    log_options = options;
    pthread_mutex_unlock(&lock);
}

void closelog(void)
{
    pthread_mutex_lock(&lock);
    log_ident = NULL;
    log_options = 0;
    pthread_mutex_unlock(&lock);
}

/* The mask (LOG_MASK, LOG_UPTO) of the priorities written; 0 leaves it
 * as it is. Returns the one before. */
int setlogmask(int mask)
{
    pthread_mutex_lock(&lock);
    int before = log_mask;
    if (mask != 0)
        log_mask = mask;
    pthread_mutex_unlock(&lock);
    return before;
}

/* `format` with each %m made the text of `error` - its own % signs
 * doubled, so they stay text - into `to`, cut short if it does not fit. */
static void expand_m(char *to, size_t room, const char *format, int error)
{
    const char *message = strerror(error);
    size_t at = 0;
    for (const char *f = format; *f && at + 1 < room; f++) {
        if (f[0] == '%' && f[1] == 'm') {
            for (const char *m = message; *m && at + 2 < room; m++) {
                if (*m == '%')
                    to[at++] = '%';
                to[at++] = *m;
            }
            f++;
        } else if (f[0] == '%' && f[1] == '%') {
            if (at + 2 >= room)
                break;
            to[at++] = '%';
            to[at++] = '%';
            f++;
        } else {
            to[at++] = *f;
        }
    }
    to[at] = 0;
}

void vsyslog(int priority, const char *format, va_list arguments)
{
    int error = errno;
    pthread_mutex_lock(&lock);
    int mask = log_mask, options = log_options;
    const char *ident = log_ident != NULL ? log_ident : getprogname();
    pthread_mutex_unlock(&lock);
    if (!(mask & LOG_MASK(LOG_PRI(priority))))
        return;

    char expanded[1024];
    expand_m(expanded, sizeof expanded, format, error);

    /* [ident] or [ident:pid], the level's word, the message, a new line. */
    char line[1024];
    int head;
    if (options & LOG_PID)
        head = snprintf(line, sizeof line, "[%s:%d] ", ident, (int)getpid());
    else
        head = snprintf(line, sizeof line, "[%s] ", ident);
    if (head < 0 || (size_t)head >= sizeof line)
        head = 0;
    int level = LOG_PRI(priority);
    const char *word = level <= LOG_ERR ? "error: " : level == LOG_WARNING ? "warning: " : "";
    int length = head + snprintf(line + head, sizeof line - (size_t)head, "%s", word);
    if ((size_t)length < sizeof line - 1) {
        va_list copy;
        va_copy(copy, arguments);
        int body = vsnprintf(line + length, sizeof line - (size_t)length, expanded, copy);
        va_end(copy);
        if (body > 0)
            length += body;
    }
    if ((size_t)length > sizeof line - 2)
        length = (int)sizeof line - 2; /* cut short: room for the new line */
    if (length > 0 && line[length - 1] == '\n')
        length--;
    line[length++] = '\n';
    __taaj_log(line, (size_t)length);
    if (options & LOG_PERROR) {
        /* ident: message, as other systems write it there. */
        char copy[1100];
        int n = snprintf(copy, sizeof copy, "%s: %.*s", ident, length - head, line + head);
        if (n > 0)
            write(STDERR_FILENO, copy, (size_t)n < sizeof copy ? (size_t)n : sizeof copy - 1);
    }
    errno = error;
}

void syslog(int priority, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    vsyslog(priority, format, arguments);
    va_end(arguments);
}
